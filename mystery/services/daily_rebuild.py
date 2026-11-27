"""mystery.services.daily_rebuild — W185-C：收盘后校验/重建当日日K。

背景（W185 A/B 的兜底）：
- A 堵住盘中在线源写入 SQLite 的半成品当日 bar；
- B 让扫描前预检不再把当日半成品误判"已最新"；
- 但历史遗留 / 其它旁路写入的当日半成品 bar 仍可能固化在库里。

本服务在**收盘后**（≥15:30）对指定股票强制从在线源重拉当日日K并 upsert
覆盖（按 date 幂等），确保当日 bar 是收盘定稿数据。盘中调用直接拒绝，
避免把新的半成品写回。失败不抛给调用方，逐票记录 errors。

设计要点：
- 复用 AnalysisService.market 的多源退避，但**直连在线源**（ths_official →
  tdx_api → tdx_local），绕开 SQLite "未过期"短路——否则当日半成品会被
  当成最新直接返回，重建无效。
- 不写大盘指数/板块（它们有自己的 W182/W183 同步链）。
- 默认处理自选股；--all 显式要求时处理全市场（耗时，谨慎）。
"""
from __future__ import annotations

import logging
import os
from typing import Dict, List, Optional

import pandas as pd

from .analyze import AnalysisService

logger = logging.getLogger(__name__)

# fuyao end-ms 落在目标日 00:00 会漏当日 bar，回看若干天再按日期精确过滤
_LOOKBACK_DAYS = int(os.environ.get('MYSTERY_REBUILD_LOOKBACK_DAYS', '8'))


def _is_after_close(now=None) -> bool:
    """是否已收盘（≥15:30，或今天非交易日）。非交易日无需重建当日 bar。"""
    from datetime import datetime
    from ..adapters.calendar import _CLOSE_HOUR, _CLOSE_MINUTE, is_trade_day
    now = now or datetime.now()
    if not is_trade_day(now):
        return True
    return (now.hour > _CLOSE_HOUR or
            (now.hour == _CLOSE_HOUR and now.minute >= _CLOSE_MINUTE))


def _fetch_online_today(svc: AnalysisService, code: str, date: str):
    """直连在线源重拉 code 的 date 当日日K（跳过 SQLite/DuckDB 缓存短路）。

    返回 (df, source)；全部失败返回 (None, '')。不走 _cache_online_bars
    （那会被 W185-A 的盘中剔除逻辑影响），这里收盘后直接 upsert。

    注意：不能用 start=end=date 单日精确查询——fuyao prices-historical 的
    end-ms 落在目标日 00:00，会把当日 bar 漏掉（get_daily 内部 date_ms
    边界）。改为回看 _LOOKBACK_DAYS 天的宽区间，再由调用方按 date 精确过滤。
    """
    from datetime import datetime, timedelta
    market = svc.market
    last_exc = None
    try:
        end_dt = datetime.strptime(date[:10], '%Y-%m-%d')
        start = (end_dt - timedelta(days=_LOOKBACK_DAYS)).strftime('%Y-%m-%d')
    except Exception:
        start, end = date, date
    else:
        end = date
    for name in ('ths_official', 'tdx_api', 'tdx_local'):
        try:
            if name == 'ths_official':
                raw = market.ths.get_daily(code, start=start, end=end)
            elif name == 'tdx_api':
                raw = market.tdx_api.get_daily(code, start=start, end=end)
            else:
                raw = market.tdx_local.get_daily(code, start=start, end=end)
            if raw is not None and not raw.empty:
                return raw, name
        except Exception as e:  # noqa: BLE001
            last_exc = e
            logger.debug(f"[daily-rebuild] {code} {name} 失败: {str(e)[:60]}")
    if last_exc:
        logger.debug(f"[daily-rebuild] {code} 全源失败: {str(last_exc)[:60]}")
    return None, ''


def rebuild_today_daily(cfg: Optional[Dict] = None,
                        symbols: Optional[List[str]] = None,
                        all_market: bool = False,
                        date: Optional[str] = None,
                        limit: Optional[int] = None) -> Dict:
    """收盘后强制重拉当日日K并覆盖 SQLite（W185-C）。

    :param symbols: 指定代码列表；缺省时用自选股
    :param all_market: True 时忽略 symbols 处理全市场（耗时，谨慎）
    :param date: 目标交易日 YYYY-MM-DD；缺省用最新交易日
    :param limit: 最多处理 N 只（调试/控时用）
    :return: {ok, date, scanned, updated, skipped, failed, errors, note}
    """
    if not _is_after_close():
        return {'ok': False, 'scanned': 0, 'updated': 0, 'failed': 0,
                'errors': [], 'note': '盘中拒绝重建（当日 bar 未收盘定稿，15:30 后再运行）'}

    from ..adapters.calendar import get_latest_trade_date
    target = (str(date)[:10] if date else None) or get_latest_trade_date()
    if not target:
        return {'ok': False, 'scanned': 0, 'updated': 0, 'failed': 0,
                'errors': [], 'note': '无法确定目标交易日（交易日历/库均为空）'}

    svc = AnalysisService(cfg)
    if all_market:
        try:
            codes = [s['code'] for s in svc.market.fetch_stock_list()]
        except Exception as e:
            return {'ok': False, 'date': target, 'scanned': 0, 'updated': 0,
                    'failed': 0, 'errors': [str(e)[:80]], 'note': '证券列表获取失败'}
    elif symbols:
        codes = list(symbols)
    else:
        from .watchlist import load_watchlist
        try:
            codes = [w['code'] if isinstance(w, dict) else w
                     for w in load_watchlist()]
        except Exception:
            codes = []
    if not codes:
        return {'ok': False, 'date': target, 'scanned': 0, 'updated': 0,
                'failed': 0, 'errors': [], 'note': '待重建股票列表为空'}
    if limit:
        codes = codes[:limit]

    from ..adapters import codes as _codes
    db = svc.market.db
    scanned = updated = skipped = failed = 0
    errors: List[str] = []
    for code in codes:
        scanned += 1
        try:
            db_code = _codes.db_code_of(code)
            raw, source = _fetch_online_today(svc, code, target)
            if raw is None or raw.empty:
                failed += 1
                if len(errors) < 10:
                    errors.append(f"{code}: 在线源无当日数据")
                continue
            raw = raw.copy()
            if '日期' in raw.columns:
                raw['日期'] = pd.to_datetime(raw['日期']).dt.strftime('%Y-%m-%d')
            # 只保留目标交易日，避免在线源返回多余历史行反复覆盖
            raw = raw[raw['日期'] == target]
            if raw.empty:
                failed += 1
                if len(errors) < 10:
                    errors.append(f"{code}: 在线源未返回 {target}")
                continue
            db.upsert_kline(raw, db_code, 'daily')
            updated += 1
            logger.debug(f"[daily-rebuild] {code}({source}) 重建 {target} 完成")
        except Exception as e:  # noqa: BLE001
            failed += 1
            if len(errors) < 10:
                errors.append(f"{code}: {str(e)[:60]}")
    return {'ok': failed == 0, 'date': target, 'scanned': scanned,
            'updated': updated, 'skipped': skipped, 'failed': failed,
            'errors': errors,
            'note': f'收盘重建完成：{updated}/{scanned} 只当日 bar 已用定稿数据覆盖'}

"""mystery.services.valuation_sync — W187：收盘后批量估值 + 股息率同步。

与 W186（扫描时缺财务逐票在线补）互补：本服务每日收盘后台一次性把自选股
估值与股息率刷进本地库，让扫描链直接命中缓存、零外呼。

两阶段（实测 O3，250 只自选股）：
- 估值快照 valuations-snapshot：100 只/批 × 3 批 ≈ 3.4s，取 PE(TTM/MRQ)/PB/PS/PCF；
- 现价 prices-snapshot：100 只/批 × 3 批 ≈ 数秒，作为股息率分母；
- 股息 corp-actions：**逐票**接口（~0.84s/只，250 只 ≈ 3.5min），取近 12 个月
  每股现金分红 → TTM 股息率%。

写入 stock_financial_data（按 (code, report_date) 幂等、列级 COALESCE 合并）：
- PE/PB 走新列 PE/PB；
- 股息率% → dividend_yield；近12个月每股股息(元) → dividend_per_share。

设计要点：
- 默认自选股；--all 全市场；--limit 控时；--skip-dividend 只刷估值（快）。
- 收盘后运行（≥15:30 或周末），盘中默认拒绝（--force 可强跑）：
  估值快照/现价盘中在变，且写入的是当日定稿口径，与 W185 收盘口径一致。
- 失败逐票记录、不抛给调用方；单票股息失败不影响估值写入。
"""
from __future__ import annotations

import logging
import os
from datetime import datetime, timedelta
from typing import Dict, List, Optional, Tuple

logger = logging.getLogger(__name__)

# 每批 thscodes 上限（fuyao valuations-snapshot 文档：up to 100 raw codes）
_BATCH = int(os.environ.get('MYSTERY_VALUATION_BATCH', '100'))
# TTM 股息回看窗口（天）
_TTM_DAYS = int(os.environ.get('MYSTERY_DIVIDEND_LOOKBACK_DAYS', '365'))


def _is_after_close(now=None) -> bool:
    """复用 W185 的收盘口径（≥15:30 或周末）。"""
    from .daily_rebuild import _is_after_close as _impl
    return _impl(now)


def _items(raw) -> List[Dict]:
    """fuyao 返回既可能是扁平 [{thscode,...}] 也可能 [{item:[...]}]，统一展开。"""
    out: List[Dict] = []
    for x in (raw or []):
        if not isinstance(x, dict):
            continue
        it = x.get('item')
        if isinstance(it, list):
            out.extend(d for d in it if isinstance(d, dict))
        else:
            out.append(x)
    return out


def compute_ttm_dividend(events: List[Dict], price: Optional[float],
                         now: Optional[datetime] = None,
                         lookback_days: int = _TTM_DAYS) -> Tuple[Optional[float], Optional[float]]:
    """由 corp-actions 事件算 (股息率%, 近12个月每股股息元)。

    :param events: [{ex_date_ms, dividend_per_share, ...}]（除权事件）
    :param price: 现价（股息率分母）；None/<=0 时股息率返回 None
    :return: (yield_pct, per_share)；无有效分红时 per_share=None，yield=None
    """
    now = now or datetime.now()
    cutoff = now - timedelta(days=lookback_days)
    total = 0.0
    hit = 0
    for ev in events or []:
        if not isinstance(ev, dict):
            continue
        ms = ev.get('ex_date_ms')
        dps = ev.get('dividend_per_share')
        if not ms or dps in (None, ''):
            continue
        try:
            ex_dt = datetime.fromtimestamp(float(ms) / 1000)
            dps_f = float(dps)
        except (TypeError, ValueError, OSError, OverflowError):
            continue
        # 只统计回看窗口内的除权（未来除权不算）
        if cutoff <= ex_dt <= now:
            total += dps_f
            hit += 1
    per_share = round(total, 4) if hit else None
    if not per_share or not price or price <= 0:
        return None, per_share
    return round(total / float(price) * 100, 4), per_share


def _batch_fetch(svc, command: str, ths_codes: List[str], timeout: int = 90) -> Dict[str, Dict]:
    """按 100 只/批调用 fuyao 批量命令，返回 {thscode: item}。"""
    ths = svc.market.ths
    out: Dict[str, Dict] = {}
    for i in range(0, len(ths_codes), _BATCH):
        batch = ths_codes[i:i + _BATCH]
        try:
            raw = ths._run_fuyao([command, '--thscodes', ','.join(batch)],
                                 timeout=timeout)
        except Exception as e:  # noqa: BLE001
            logger.warning(f"[valuation-sync] {command} 批次 {i//_BATCH+1} 失败: {str(e)[:80]}")
            continue
        for it in _items(raw):
            code = it.get('thscode')
            if code:
                out[code] = it
    return out


def _latest_report_date(svc, code: str, fallback: str) -> str:
    """优先库内已有 report_date，避免为估值快照新建多余财报行。"""
    try:
        fin = svc.market.db.get_financial(code) or {}
        rd = fin.get('report_date')
        if rd:
            return rd
    except Exception:  # noqa: BLE001
        pass
    return fallback


def sync_valuations(cfg: Optional[Dict] = None,
                    symbols: Optional[List[str]] = None,
                    all_market: bool = False,
                    limit: Optional[int] = None,
                    skip_dividend: bool = False,
                    force: bool = False) -> Dict:
    """收盘后批量同步估值与股息率到本地财务库。

    :param symbols: 指定代码列表；缺省自选股
    :param all_market: True 忽略 symbols 处理全市场（慢，谨慎）
    :param limit: 最多处理 N 只（调试/控时）
    :param skip_dividend: 跳过逐票股息（只刷估值，秒级完成）
    :param force: 忽略盘中拒绝（调试用）
    :return: {ok, scanned, valuation_n, dividend_n, updated, failed, errors, note}
    """
    if not force and not _is_after_close():
        return {'ok': False, 'scanned': 0, 'valuation_n': 0, 'dividend_n': 0,
                'updated': 0, 'failed': 0, 'errors': [],
                'note': '盘中拒绝批量估值同步（估值/现价盘中在变，15:30 后运行；--force 可强跑）'}

    from .analyze import AnalysisService
    svc = AnalysisService(cfg)
    if all_market:
        try:
            codes = [s['code'] if isinstance(s, dict) else s
                     for s in svc.market.fetch_stock_list()]
        except Exception as e:  # noqa: BLE001
            return {'ok': False, 'scanned': 0, 'valuation_n': 0, 'dividend_n': 0,
                    'updated': 0, 'failed': 0, 'errors': [str(e)[:80]],
                    'note': '证券列表获取失败'}
    elif symbols:
        codes = list(symbols)
    else:
        from .watchlist import load_watchlist
        try:
            codes = [w['code'] if isinstance(w, dict) and 'code' in w
                     else (w if isinstance(w, str) else w.get('symbol'))
                     for w in load_watchlist()]
        except Exception:  # noqa: BLE001
            codes = []
    codes = [c for c in codes if c]
    if not codes:
        return {'ok': False, 'scanned': 0, 'valuation_n': 0, 'dividend_n': 0,
                'updated': 0, 'failed': 0, 'errors': [], 'note': '待同步股票列表为空'}
    if limit:
        codes = codes[:limit]

    ths = svc.market.ths
    db = svc.market.db
    ths_codes = [ths._to_ths_code(c) for c in codes]
    now = datetime.now()

    # 阶段1：批量估值快照（PE/PB/PS/PCF）
    vals = _batch_fetch(svc, 'valuations-snapshot', ths_codes, timeout=90)

    # 阶段2：批量现价（股息率分母）
    prices: Dict[str, float] = {}
    if not skip_dividend:
        snaps = _batch_fetch(svc, 'prices-snapshot', ths_codes, timeout=60)
        for tc, it in snaps.items():
            p = it.get('last_price')
            try:
                prices[tc] = float(p) if p not in (None, '') else 0.0
            except (TypeError, ValueError):
                prices[tc] = 0.0

    try:
        fallback_rd = (ths._latest_report_quarters(1) or [''])[0]
    except Exception:  # noqa: BLE001
        fallback_rd = ''

    scanned = valuation_n = dividend_n = updated = failed = 0
    errors: List[str] = []
    for code, tc in zip(codes, ths_codes):
        scanned += 1
        try:
            rec = vals.get(tc)
            pe = pb = None
            if rec:
                for src, dst in (('pe_ttm', 'pe'), ('pb_mrq', 'pb')):
                    v = rec.get(src)
                    if v not in (None, ''):
                        try:
                            if dst == 'pe':
                                pe = float(v)
                            else:
                                pb = float(v)
                        except (TypeError, ValueError):
                            pass
                if pe is not None or pb is not None:
                    valuation_n += 1

            dyield = dps = None
            if not skip_dividend:
                try:
                    raw_ev = ths._run_fuyao(['corp-actions', '--thscode', tc], timeout=30)
                    dyield, dps = compute_ttm_dividend(_items(raw_ev), prices.get(tc), now)
                    if dyield is not None or dps is not None:
                        dividend_n += 1
                except Exception as e:  # noqa: BLE001
                    if len(errors) < 10:
                        errors.append(f"{code}: 股息失败 {str(e)[:50]}")

            if pe is None and pb is None and dps is None:
                failed += 1
                if len(errors) < 10:
                    errors.append(f"{code}: 估值与股息均无数据")
                continue

            rd = _latest_report_date(svc, code, fallback_rd) or fallback_rd
            if not rd:
                failed += 1
                if len(errors) < 10:
                    errors.append(f"{code}: 无 report_date，跳过写库")
                continue
            db.set_financial(code, rd, pe=pe, pb=pb,
                             dividend_yield=dyield, dividend_per_share=dps)
            updated += 1
        except Exception as e:  # noqa: BLE001
            failed += 1
            if len(errors) < 10:
                errors.append(f"{code}: {str(e)[:60]}")

    note = (f"批量估值同步：{valuation_n} 只估值 / {dividend_n} 只股息 / "
            f"{updated}/{scanned} 只写库")
    return {'ok': failed == 0, 'scanned': scanned, 'valuation_n': valuation_n,
            'dividend_n': dividend_n, 'updated': updated, 'failed': failed,
            'errors': errors, 'note': note}

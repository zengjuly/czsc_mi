"""mystery.adapters.calendar — 交易日历（迁自 trade_calendar.py，akshare 在线 + DB 兜底）。

三层缓存：进程内存（TTL 600s）→ 磁盘 data/calendar-cache.json（TTL 24h）→ akshare 在线。
磁盘层消除"每次进程冷启动都打一次在线日历"的卡顿（实测 4~36s）。
"""
from __future__ import annotations

import json
import logging
import os
import threading
import time
from datetime import datetime, timedelta
from typing import List, Optional

logger = logging.getLogger(__name__)

_CALENDAR_TTL = 600
_DISK_TTL = 24 * 3600
_calendar_cache: Optional[List[str]] = None
_calendar_ts: float = 0.0
_calendar_lock = threading.Lock()

_REPO_ROOT = os.path.dirname(os.path.dirname(os.path.dirname(os.path.abspath(__file__))))
_DISK_CACHE_PATH = os.environ.get(
    "MYSTERY_CALENDAR_CACHE",
    os.path.join(_REPO_ROOT, "data", "calendar-cache.json"),
)

# 收盘时间（当日 15:30 前视为盘中，最新交易日回退上一交易日）
_CLOSE_HOUR, _CLOSE_MINUTE = 15, 30


def _fetch_online_calendar() -> List[str]:
    """akshare 全市场交易日历（含过去+未来），失败返回空列表。

    W144: akshare 1.20.45+ 将 tool_trade_date_hist_sina 更名为
    calendar_trade_date_hist_sina，旧名已删除。优先用新名，回退旧名兼容老版本。
    """
    try:
        import akshare as ak
        # W144: 新 API 优先，旧 API 兜底（列名均为 trade_date）
        if hasattr(ak, 'calendar_trade_date_hist_sina'):
            df = ak.calendar_trade_date_hist_sina()
        else:
            df = ak.tool_trade_date_hist_sina()
        dates = sorted(str(d) for d in df['trade_date'])
        if dates:
            logger.debug(f"📅 在线交易日历获取成功: {len(dates)} 条 "
                         f"({dates[0]} ~ {dates[-1]})")
        return dates
    except Exception as e:
        logger.warning(f"⚠️ 在线交易日历获取失败({str(e)[:80]})，回退主库")
        return []


def _load_disk_calendar() -> List[str]:
    """磁盘日历缓存（24h 内有效），损坏/过期返回空列表。"""
    try:
        if os.path.exists(_DISK_CACHE_PATH) and \
                time.time() - os.path.getmtime(_DISK_CACHE_PATH) < _DISK_TTL:
            with open(_DISK_CACHE_PATH, encoding='utf-8') as f:
                dates = json.load(f)
            if isinstance(dates, list) and dates:
                return [str(d) for d in dates]
    except Exception as e:
        logger.debug(f"日历磁盘缓存读取失败: {str(e)[:60]}")
    return []


def _save_disk_calendar(dates: List[str]) -> None:
    try:
        os.makedirs(os.path.dirname(_DISK_CACHE_PATH), exist_ok=True)
        tmp = _DISK_CACHE_PATH + '.tmp'
        with open(tmp, 'w', encoding='utf-8') as f:
            json.dump(dates, f, ensure_ascii=False)
        os.replace(tmp, _DISK_CACHE_PATH)
    except Exception as e:
        logger.debug(f"日历磁盘缓存写入失败: {str(e)[:60]}")


def _get_db_max_date() -> Optional[str]:
    """本地库最新交易日（回退用）。"""
    try:
        from ..store.db import MysteryDB
        db = MysteryDB()
        conn = db._connect()
        try:
            row = conn.execute(
                "SELECT MAX(date) FROM stock_kline_data WHERE period='daily'"
            ).fetchone()
            return str(row[0]) if row and row[0] else None
        finally:
            conn.close()
    except Exception as e:
        logger.warning(f"⚠️ 本地库最新交易日获取失败: {e}")
        return None


def _calendar_dates() -> List[str]:
    """日历三层缓存取数：进程内存（TTL 600s）→ 磁盘（24h）→ akshare 在线。"""
    global _calendar_cache, _calendar_ts
    with _calendar_lock:
        if _calendar_cache is None or time.time() - _calendar_ts > _CALENDAR_TTL:
            dates = _load_disk_calendar()
            if not dates:
                dates = _fetch_online_calendar()
                if dates:
                    _save_disk_calendar(dates)
            if dates:
                _calendar_cache = dates
                _calendar_ts = time.time()
        else:
            dates = _calendar_cache
    return dates or []


# ---------------- W185：盘中未完结日K防护 ----------------
def is_intraday(now: Optional[datetime] = None) -> bool:
    """交易日 15:30 前视为盘中（当日日K尚未收盘定稿）。

    与 get_latest_trade_date 的 15:30 口径完全一致；非交易日恒 False。
    """
    now = now or datetime.now()
    return (is_trade_day(now)
            and (now.hour < _CLOSE_HOUR
                 or (now.hour == _CLOSE_HOUR and now.minute < _CLOSE_MINUTE)))


def unclosed_daily_date(now: Optional[datetime] = None) -> Optional[str]:
    """盘中返回今日日期 YYYY-MM-DD（当日日K未定稿），收盘后/非交易日 None。"""
    now = now or datetime.now()
    return now.date().isoformat() if is_intraday(now) else None


def drop_unclosed_daily(df, now: Optional[datetime] = None,
                        date_col: Optional[str] = None):
    """剔除盘中未收盘定稿的当日日K行（W185-A）。

    收盘后 / 非交易日 / 无 DataFrame 或日期列 → 原样返回（不复制）。
    用于所有写 SQLite 日K的入口，杜绝盘中半成品 bar 固化后被误判「已最新」。
    """
    if df is None or getattr(df, 'empty', True):
        return df
    d = unclosed_daily_date(now)
    if not d:
        return df
    cols = getattr(df, 'columns', None)
    if cols is None:
        return df
    col = date_col or ('日期' if '日期' in cols else
                       ('date' if 'date' in cols else None))
    if col is None:
        return df
    mask = df[col].astype(str).str[:10] != d
    if bool(mask.all()):
        return df
    return df[mask].reset_index(drop=True)


def is_trade_day(d: Optional[datetime] = None) -> bool:
    """该日是否交易日（同一日历缓存；日历不可用 → 周一~周五兜底）。

    扫描前自动同步用它把「周末/节假日」也视为已收盘：这些日子没有盘中
    行情，落后时直接走全量同步，而不是「仅更新待分析股票」。
    """
    day = (d or datetime.now()).date().isoformat()
    dates = _calendar_dates()
    if dates:
        return day in set(dates)
    return (d or datetime.now()).weekday() < 5


def get_latest_trade_date(now: Optional[datetime] = None) -> Optional[str]:
    """真实最新交易日：

    1. 在线交易日历（TTL 缓存）≤ 今天的最大交易日；盘中(15:30 前)回退上一交易日。
    2. 在线失败 → 本地库 MAX(date)。
    """
    now = now or datetime.now()
    today = now.date()
    dates = _calendar_dates()

    if dates:
        if now.hour < _CLOSE_HOUR or \
                (now.hour == _CLOSE_HOUR and now.minute < _CLOSE_MINUTE):
            cutoff = (today - timedelta(days=1)).isoformat()
        else:
            cutoff = today.isoformat()
        valid = [d for d in dates if d <= cutoff]
        if valid:
            return valid[-1]
        if dates:
            return dates[0]
    return _get_db_max_date()

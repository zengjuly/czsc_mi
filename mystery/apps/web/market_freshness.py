"""W163：指数快照新鲜度判定（纯函数，零 Streamlit / 零 IO）。

报告详情页的「各大指数研判」优先用 scan job 落库时的指数快照；若扫描当时
数据源异常（如缺 fuyao API key）快照会停在旧日期。事后修好数据源、库已更新，
详情页仍显示旧快照日期。本模块提供纯函数比较快照与实时数据的最大日期，
仅当快照明显落后时回退实时数据，正常情况仍尊重 job 快照（与所选任务一致）。
"""
from __future__ import annotations

from typing import List

__all__ = ["fresh_indexes"]


def _max_date(items: List[dict]) -> str:
    ds = [str(x.get("date") or "")[:10] for x in items
          if isinstance(x, dict) and x.get("date")]
    return max(ds) if ds else ""


def fresh_indexes(snapshot: list, live: list) -> list:
    """快照过旧时回退实时数据。

    - 快照为空 → 用实时；实时为空 → 用快照。
    - 两边都有：实时最大日期 > 快照最大日期（或快照无日期）→ 用实时；否则保留快照。
    """
    snap = list(snapshot or [])
    fresh = list(live or [])
    if not snap or not fresh:
        return snap or fresh
    sd, fd = _max_date(snap), _max_date(fresh)
    if fd and ((not sd) or fd > sd):
        return fresh
    return snap

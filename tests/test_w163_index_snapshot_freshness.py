"""W163：指数快照过旧时详情页回退实时数据（大盘日期陈旧修复）。

背景：ALT 缺 fuyao API key → 指数/板块在线取数返回空，数据停在 11-17/11-20。
补 key 刷新库后，报告详情页仍优先用 job 落库时的旧指数快照（11-17），
故需比较快照与实时数据日期，快照明显落后时回退实时。
"""
from __future__ import annotations

import os
import sys

import pytest

HERE = os.path.dirname(__file__)
ROOT = os.path.dirname(HERE)
if ROOT not in sys.path:
    sys.path.insert(0, ROOT)

from mystery.apps.web.market_freshness import fresh_indexes as _fresh_indexes  # noqa: E402


def _idx(date, close):
    return {"name": "上证指数", "code": "000001.SH", "date": date, "close": close}


def test_snapshot_fresh_keeps_snapshot():
    snap = [_idx("2026-11-24", 3548.37)]
    live = [_idx("2026-11-24", 3548.37)]
    assert _fresh_indexes(snap, live) == snap


def test_snapshot_stale_falls_back_to_live():
    snap = [_idx("2026-11-17", 3584.58)]
    live = [_idx("2026-11-24", 3548.37)]
    out = _fresh_indexes(snap, live)
    assert out == live and out[0]["date"] == "2026-11-24"


def test_snapshot_no_date_falls_back_to_live():
    snap = [{"name": "上证指数", "code": "000001.SH", "close": 3584.58}]
    live = [_idx("2026-11-24", 3548.37)]
    assert _fresh_indexes(snap, live) == live


def test_live_empty_keeps_snapshot():
    snap = [_idx("2026-11-17", 3584.58)]
    assert _fresh_indexes(snap, []) == snap


def test_both_empty():
    assert _fresh_indexes([], []) == []


def test_mixed_dates_uses_max():
    # 快照里有一只较新但与实时最高日相同 → 保留快照
    snap = [_idx("2026-11-17", 1), _idx("2026-11-24", 2)]
    live = [_idx("2026-11-24", 9)]
    assert _fresh_indexes(snap, live) == snap


if __name__ == "__main__":
    pytest.main([__file__, "-q"])

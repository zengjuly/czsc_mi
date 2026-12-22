"""W164 周期分频心跳单测：调度时点 + period 过滤 + AND/OR 语义。

全部为纯函数/in-memory 假库，不依赖 streamlit / 生产 DB / 飞书网络。
"""
from datetime import datetime

import pytest

from mystery.services import watch_schedule, watch_service


# ---------- 调度时点 ----------
@pytest.mark.parametrize("dt,expected", [
    # 30m K 完整时点
    (datetime(2026, 11, 25, 10, 1), ["30m"]),
    (datetime(2026, 11, 25, 10, 31), ["30m", "60m"]),
    (datetime(2026, 11, 25, 11, 1), ["30m"]),
    (datetime(2026, 11, 25, 11, 31), ["30m", "60m"]),
    (datetime(2026, 11, 25, 13, 31), ["30m"]),
    (datetime(2026, 11, 25, 14, 1), ["30m", "60m"]),
    (datetime(2026, 11, 25, 14, 31), ["30m"]),
    (datetime(2026, 11, 25, 15, 1), ["30m", "60m"]),
    # 日线（工作日 18:00，日报同步后）
    (datetime(2026, 11, 25, 18, 0), ["daily"]),
    # 周五：日线 + 周线
    (datetime(2026, 11, 27, 18, 0), ["daily", "weekly"]),
    # 非触发时刻
    (datetime(2026, 11, 25, 10, 15), []),
    (datetime(2026, 11, 25, 12, 1), []),  # 午休
    (datetime(2026, 11, 25, 13, 1), []),  # 下午第一根30m未收完
    # 周末
    (datetime(2026, 11, 28, 10, 1), []),  # 周六
    (datetime(2026, 11, 29, 18, 15), []),  # 周日
])
def test_due_periods(dt, expected):
    assert watch_schedule.due_periods(dt) == expected


def test_due_periods_custom_daily_hm():
    dt = datetime(2026, 11, 25, 18, 30)
    assert "daily" in watch_schedule.due_periods(dt, daily_hm=(18, 30))
    assert watch_schedule.due_periods(dt) == []


def test_heartbeat_cron_hints_contains_key_slots():
    hints = watch_schedule.heartbeat_cron_hints()
    assert "1 10" in hints and "31 10" in hints
    assert "0 18" in hints


# ---------- evaluate_all period 过滤 ----------
class _FakeDB:
    """最小假库：只实现 evaluate_all 用到的接口。"""

    def __init__(self, rules, bars):
        self._rules = rules
        self._bars = bars
        self.hits = []

    def list_rules(self, enabled_only=False):
        return [r for r in self._rules if (not enabled_only or r.get("enabled", 1))]

    def load_kline(self, code, period="daily"):
        return self._bars.get((code, period))

    def _connect(self):
        raise NotImplementedError

    def mark_rule_hit(self, rid, today):
        self.hits.append((rid, today))


def _bars_df(closes):
    import pandas as pd
    return pd.DataFrame({"date": [f"2026-11-{i+1:02d}" for i in range(len(closes))],
                         "close": closes})


def _rule(rid, logic, conds, symbol="600150.SH"):
    return {"id": rid, "symbol": symbol, "name": f"r{rid}", "logic": logic,
            "reason": "", "enabled": 1, "notify": 0, "conditions": conds}


def test_or_rule_only_evaluates_due_period():
    """OR 规则：本次只给 30m 周期，daily 条件不参与；30m 命中即整体命中。"""
    import pandas as pd
    db = _FakeDB(
        rules=[_rule(1, "OR", [
            {"metric": "ma", "period": "daily", "op": "below", "n": 200},
            {"metric": "ma", "period": "30m", "op": "above", "n": 3},
        ])],
        bars={("sh.600150", "daily"): _bars_df([10] * 201),
              ("sh.600150", "30m"): None},
    )
    # 通过 monkeypatch 替换 _bars，绕开分钟表 DB 依赖
    called = {}

    def fake_bars(d, symbol, period):
        called[period] = True
        return _bars_df([1, 2, 3, 4, 5]) if period == "30m" else None

    orig = watch_service._bars
    watch_service._bars = fake_bars
    try:
        res = watch_service.evaluate_all(db, periods=["30m"], notify=False)
        assert set(called) == {"30m"}, "只应取 30m 数据"
        assert res["rows"][0]["hit"] is True  # MA3 上方，OR 命中
    finally:
        watch_service._bars = orig


def test_and_rule_skipped_when_periods_incomplete():
    """AND 规则跨周期：本次只给 30m（未覆盖 daily），应跳过不评估。"""
    db = _FakeDB(
        rules=[_rule(2, "AND", [
            {"metric": "ma", "period": "daily", "op": "above", "n": 3},
            {"metric": "ma", "period": "30m", "op": "above", "n": 3},
        ])],
        bars={},
    )
    orig = watch_service._bars
    watch_service._bars = lambda d, s, p: _bars_df([1, 2, 3, 4, 5])
    try:
        res = watch_service.evaluate_all(db, periods=["30m"], notify=False)
        assert res["rows"] == [], "AND 跨周期未齐备应跳过"
    finally:
        watch_service._bars = orig


def test_and_rule_evaluates_when_all_periods_present():
    db = _FakeDB(
        rules=[_rule(3, "AND", [
            {"metric": "ma", "period": "daily", "op": "above", "n": 3},
            {"metric": "ma", "period": "30m", "op": "above", "n": 3},
        ])],
        bars={},
    )
    orig = watch_service._bars
    watch_service._bars = lambda d, s, p: _bars_df([1, 2, 3, 4, 5])
    try:
        res = watch_service.evaluate_all(db, periods=["daily", "30m"], notify=False)
        assert len(res["rows"]) == 1 and res["rows"][0]["hit"] is True
    finally:
        watch_service._bars = orig


def test_no_rules_for_period_skipped():
    db = _FakeDB(
        rules=[_rule(4, "OR", [{"metric": "ma", "period": "weekly", "op": "above", "n": 3}])],
        bars={},
    )
    orig = watch_service._bars
    watch_service._bars = lambda d, s, p: _bars_df([1, 2, 3, 4, 5])
    try:
        res = watch_service.evaluate_all(db, periods=["30m"], notify=False)
        assert res["rows"] == []
    finally:
        watch_service._bars = orig


def test_none_periods_keeps_legacy_full_eval():
    """periods=None 保持原行为：全部条件参与。"""
    db = _FakeDB(
        rules=[_rule(5, "OR", [
            {"metric": "ma", "period": "daily", "op": "below", "n": 3},
            {"metric": "ma", "period": "30m", "op": "above", "n": 3},
        ])],
        bars={},
    )
    called = {}

    def fake_bars(d, s, p):
        called[p] = True
        return _bars_df([1, 2, 3, 4, 5])

    orig = watch_service._bars
    watch_service._bars = fake_bars
    try:
        res = watch_service.evaluate_all(db, notify=False)
        assert set(called) == {"daily", "30m"}
        assert res["rows"][0]["hit"] is True
    finally:
        watch_service._bars = orig

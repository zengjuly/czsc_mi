"""W573：MA5/MA10 金叉死叉判断单测（pytest 或直接运行）。"""
import pytest
from mystery.core.macd import ma_cross, summarize


def test_golden_cross():
    closes = [10.0] * 10 + [20.0]
    r = ma_cross(closes, fast=5, slow=10)
    assert r["state"] == "金叉"
    assert r["cross"] == "golden"


def test_death_cross():
    closes = [20.0] * 10 + [10.0]
    r = ma_cross(closes, fast=5, slow=10)
    assert r["state"] == "死叉"
    assert r["cross"] == "death"


def test_deadzone_suppresses_noise():
    closes = [10.0] * 10 + [10.01]
    r = ma_cross(closes, fast=5, slow=10, deadzone_rel=0.002)
    assert r["state"] == "粘合"
    assert r["cross"] is None


def test_summary_compatible():
    r = summarize(ma_cross([10 + i * 0.1 for i in range(20)], fast=5, slow=10))
    for k in ("dif", "dea", "hist", "state", "raw_state", "cross", "bars"):
        assert k in r


def test_periods_configurable():
    closes = [10.0] * 20 + [30.0]
    r = ma_cross(closes, fast=3, slow=8)
    assert r["bars"] == 21
    assert r["dif"] is not None

"""W178：250 日线主升浪战法核心规则 + 落库/展示链路回归测试。"""
import pytest

from mystery.core import yearline_wave as yw


def _bars(n=800, start=20.0, trend=0.0, seed=1):
    import random
    random.seed(seed)
    rows, p = [], start
    for i in range(n):
        p *= 1 + trend + random.uniform(-0.008, 0.008)
        rows.append({"dt": f"2024-01-{1 + i % 28:02d}",
                     "open": p * 0.995, "high": p * 1.012, "low": p * 0.988,
                     "close": p, "volume": 1e7 + random.uniform(0, 5e6),
                     "amount": p * 1e7})
    return rows


def test_defauts_and_fields_consistent():
    """PARAM_FIELDS 的每个键都必须在 DEFAULTS 里（页面/回测单一来源护栏）。"""
    seen = set()
    for _grp, fields in yw.PARAM_FIELDS:
        for key, *_ in fields:
            seen.add(key)
            assert key in yw.DEFAULTS, f"PARAM_FIELDS 含未知键 {key}"
    for key in yw.DEFAULTS:
        assert key in seen, f"DEFAULTS 的 {key} 未出现在参数页元数据"


def test_ma_series_prefix_sum():
    closes = [1, 2, 3, 4, 5]
    ma3 = yw._ma_series(closes, 3)
    assert ma3[:2] == [None, None]
    assert ma3[2] == pytest.approx(2.0)
    assert ma3[4] == pytest.approx(4.0)


def test_stop_break_by_pct():
    """有效跌破：收盘相对年线破线 ≥3% 触发。"""
    rows = _bars(300)
    ma = {250: [rows[0]["close"] * 1.1] * len(rows)}  # 年线固定 1.1×首价
    # 构造最后一日收盘 = 年线 × 0.96 → 破线 4%
    rows[-1]["close"] = ma[250][-1] * 0.96
    r = yw.check_stop(rows, ma, len(rows) - 1, {"STOP_CONSEC_DAYS": 999})
    assert r["triggered"] is True
    assert r["by_break"] is True


def test_stop_break_by_consec():
    """有效跌破：连续 3 日收盘低于年线触发（破线幅度很小也应触发）。"""
    rows = _bars(300)
    line = rows[0]["close"]
    ma = {250: [line] * len(rows)}
    for j in range(-3, 0):
        rows[j]["close"] = line * 0.999  # 仅低 0.1%，不达 3%
    r = yw.check_stop(rows, ma, len(rows) - 1,
                      {"STOP_BREAK": 0.03, "STOP_CONSEC_DAYS": 3})
    assert r["triggered"] is True
    assert r["by_consec"] is True


def test_cross_ma_level_not_price():
    """穿：只有均线级上穿才算，股价上穿不算。"""
    ma = {5: [9, 11], 25: [10, 10]}  # MA5 上穿 MA25
    r = yw.detect_cross(ma, 1, {"CROSS_MA": 25, "CROSS_MA_AUX": 25})
    assert r["cross"] is True


def test_evaluate_returns_json_serializable():
    import json
    a = yw.evaluate(_bars(), params=None, context={"symbol": "sh.600150", "name": "test"})
    json.dumps(a)  # 不抛异常即通过
    assert a["verdict"] in ("候选", "观察", "回避")
    assert "disclaimer" in a
    c = yw.compact(a)
    json.dumps(c)


def test_cluster_looks_back_before_breakout():
    """粘：突破前的粘合应被识别（穿日发散不影响回溯判定）。"""
    # 构造前段横盘（均线粘合）后段拉升
    rows = _bars(800, start=10.0, trend=0.0, seed=7)
    for r in rows[-30:]:
        r["close"] *= 1.3  # 末段拉高 → 当日发散
    ma = {n: yw._ma_series([r["close"] for r in rows], n)
          for n in (5, 10, 20, 25, 30, 60)}
    r = yw.assess_cluster(rows, ma, len(rows) - 1,
                          {"CLUSTER_MAX": 0.5, "CLUSTER_DAYS": 5,
                           "CLUSTER_LOOKBACK": 60})
    assert r["ok"] is True
    assert r["hit_date"] is not None


def test_filter_chase_reject():
    """不追高：股价偏离 MA250 过大应否决。"""
    rows = _bars(400)
    ma = {5: [rows[-1]["close"]] * 400, 250: [rows[-1]["close"] / 1.3] * 400}
    r = yw.check_filters(rows, ma, len(rows) - 1, {"CHASE_MA250_MAX": 0.15})
    assert r["chase_ok"] is False

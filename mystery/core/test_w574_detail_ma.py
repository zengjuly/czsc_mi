"""W574：个股详情 Web/Excel 的 MA5/MA10 金叉死叉展示字段单测。

覆盖：
- AnalysisResult.to_dict() 含 ma_cross 字段（默认值空 dict，JSON 可序列化）；
- Excel `_ma_state_text` 只读 payload.ma_cross[freq].state，缺字段显示 '—'；
- Excel 汇总列 / 明细列含 MA30/MA60；
- `_flat` 拍平 ma_30/ma_60。
"""
import pytest


def test_ma_cross_field_in_to_dict():
    from mystery.core.models import AnalysisResult
    r = AnalysisResult(symbol="000100.SZ")
    d = r.to_dict()
    assert "ma_cross" in d
    assert d["ma_cross"] == {}


def test_ma_cross_field_roundtrip():
    from mystery.core.models import AnalysisResult
    payload = {"symbol": "000100.SZ",
               "ma_cross": {"30m": {"state": "死叉", "dif": 4.836, "dea": 4.846}}}
    # 模拟 _result_from_payload 的恢复口径（真实函数在 services.analyze）
    from mystery.services.analyze import _result_from_payload
    r = _result_from_payload(payload)
    assert r.ma_cross.get("30m", {}).get("state") == "死叉"


def test_excel_ma_state_text():
    from mystery.apps.reports.excel_report import _ma_state_text
    d = {"ma_cross": {"30m": {"state": "金叉"}, "60m": {"state": "粘合"}}}
    assert _ma_state_text(d, "30m") == "金叉"
    assert _ma_state_text(d, "60m") == "粘合"
    assert _ma_state_text({}, "30m") == "—"
    assert _ma_state_text({"ma_cross": {"30m": {}}}, "30m") == "—"


def test_excel_summary_cols_have_ma():
    from mystery.apps.reports.excel_report import SUMMARY_COLS
    keys = [c[0] for c in SUMMARY_COLS]
    assert "ma_30" in keys and "ma_60" in keys


def test_excel_flat_ma():
    from mystery.apps.reports.excel_report import _flat
    d = {"symbol": "000100.SZ",
         "ma_cross": {"30m": {"state": "死叉"}, "60m": {"state": "金叉"}}}
    row = _flat(d)
    assert row["ma_30"] == "死叉"
    assert row["ma_60"] == "金叉"


def test_excel_detail_ma_section():
    from mystery.apps.reports.excel_report import _detail_flat
    d = {"symbol": "000100.SZ",
         "ma_cross": {"30m": {"state": "死叉", "dif": 4.836, "dea": 4.846,
                              "hist": -0.01, "ts": "2026-12-15 15:00",
                              "fast": 5, "slow": 10}}}
    flat = _detail_flat(d)
    assert flat.get("MA.30m状态") == "死叉"
    assert flat.get("MA.30mMA5") == 4.836
    assert flat.get("MA.30mMA10") == 4.846

"""W177：Excel 报告个股详情补 MACD 状态（5周线 / MACD30 / MACD60 + 明细）。

根因：Web 扫描结果表格读 payload 顶层 ``above_5w`` / ``macd`` 展示三列，
但 ``reports.excel_report`` 的汇总页与个股详情补充列从未读取这些字段，
导致下载的 Excel 里没有 MACD 状态。

全部离线：内存 payload + 内存 workbook，零网络、零生产库改动。
"""
from __future__ import annotations

import io

from mystery.apps.reports import excel_report as er


def _macd(s30="金叉", s60="死叉"):
    return {
        "30m": {"state": s30, "dif": 0.12, "dea": 0.08, "hist": 0.04,
                "ts": "2026-11-26 15:31:19"},
        "60m": {"state": s60, "dif": -0.53, "dea": -0.59, "hist": 0.12,
                "ts": "2026-11-26 15:31:19"},
    }


def _result(macd=None, above_5w=None):
    return {
        "symbol": "600150.SH", "name": "中国船舶", "trade_date": "2026-11-26",
        "score": 80.0, "price": 30.5,
        "above_5w": above_5w,
        "macd": macd if macd is not None else {},
    }


def test_five_week_and_macd_state_text():
    assert er._five_week_text({"above_5w": True}) == "站上"
    assert er._five_week_text({"above_5w": False}) == "跌破"
    assert er._five_week_text({}) == "—"
    assert er._macd_state_text(
        {"macd": {"30m": {"state": "金叉"}}}, "30m") == "金叉"
    assert er._macd_state_text(
        {"macd": {"60m": {"state": "死叉"}}}, "60m") == "死叉"
    assert er._macd_state_text({}, "30m") == "—"


def test_flat_contains_state_cols():
    row = er._flat(_result(_macd(), True))
    assert row["above_5w"] == "站上"
    assert row["macd_30"] == "金叉"
    assert row["macd_60"] == "死叉"


def test_detail_flat_contains_macd_detail_cols():
    row = er._detail_flat(_result(_macd(), None))
    assert row["MACD.30m状态"] == "金叉"
    assert row["MACD.30mDIF"] == 0.12
    assert row["MACD.30mDEA"] == 0.08
    assert row["MACD.30m柱"] == 0.04
    assert row["MACD.60m状态"] == "死叉"
    assert row["MACD.60mDIF"] == -0.53
    assert row["MACD.60m时间"] == "2026-11-26 15:31:19"


def test_excel_bytes_has_macd_columns(monkeypatch):
    from mystery.services import watchlist as wl
    monkeypatch.setattr(wl, "load_tdx_boards", lambda: {})

    data = er.excel_bytes([_result(_macd(), True)])
    from openpyxl import load_workbook
    ws = load_workbook(io.BytesIO(data))["汇总报告"]
    hdr = [c.value for c in ws[1]]
    for col in ("5周线", "MACD30", "MACD60",
                "MACD.30m状态", "MACD.60m状态"):
        assert col in hdr, f"缺少列 {col}"
    row = dict(zip(hdr, [c.value for c in ws[2]]))
    assert row["5周线"] == "站上"
    assert row["MACD30"] == "金叉"
    assert row["MACD60"] == "死叉"
    assert row["MACD.30m状态"] == "金叉"
    assert row["MACD.60m状态"] == "死叉"
    assert row["MACD.30mDIF"] == 0.12


def test_excel_bytes_old_result_dash(monkeypatch):
    """历史任务 payload 无 macd/above_5w 时显示 '—'，不报错。"""
    from mystery.services import watchlist as wl
    monkeypatch.setattr(wl, "load_tdx_boards", lambda: {})

    data = er.excel_bytes([_result({}, None)])
    from openpyxl import load_workbook
    ws = load_workbook(io.BytesIO(data))["汇总报告"]
    hdr = [c.value for c in ws[1]]
    row = dict(zip(hdr, [c.value for c in ws[2]]))
    assert row["5周线"] == "—"
    assert row["MACD30"] == "—"
    assert row["MACD60"] == "—"

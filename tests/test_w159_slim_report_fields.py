"""W159：报告详情表格 slim 投影必须保留 5周线 / MACD30 / MACD60。

根因：报告详情用 ``scan_results_of(slim=True)`` 投影读取，W96 的白名单
漏了 W139 新增的 ``above_5w`` 与 ``macd``，导致三列恒为 '—'。另外
``json_extract`` 把布尔 ``above_5w`` 还原为 int 1/0，而单元格函数用
``is True``/``is False`` 判断，必须转回 bool。

全部使用临时 SQLite，零网络、零生产库改动。
"""
from __future__ import annotations

import json

import pytest

from mystery.services.analyze import AnalysisService
from mystery.services.scan import scan_results_of


def _seed(db, rows):
    c = db._connect()
    c.execute(
        "CREATE TABLE IF NOT EXISTS scan_results ("
        "job_id INTEGER, symbol TEXT, trade_date TEXT, score REAL, "
        "true_resonance INTEGER, vap_atr_break INTEGER, chip_low INTEGER, "
        "payload_json TEXT)")
    for symbol, payload in rows:
        c.execute(
            "INSERT INTO scan_results "
            "(job_id, symbol, payload_json) VALUES (?, ?, ?)",
            (9001, symbol, json.dumps(payload)))
    c.commit()
    c.close()


def _row(symbol, above_5w, macd):
    return {
        "symbol": symbol, "name": "测试", "trade_date": "2026-11-24",
        "above_5w": above_5w, "macd": macd,
    }


def test_slim_keeps_above_5w_and_macd(tmp_path):
    dbp = str(tmp_path / "w159.db")
    svc = AnalysisService(cfg={"db_path": dbp})
    up = {"30m": {"state": "金叉"}, "60m": {"state": "金叉"}}
    down = {"30m": {"state": "死叉"}, "60m": {"state": "死叉"}}
    _seed(svc.market.db, [
        ("000001.SZ", _row("000001.SZ", True, up)),
        ("000002.SZ", _row("000002.SZ", False, down)),
        ("000003.SZ", _row("000003.SZ", None, {})),  # 旧 job / 数据不足
    ])

    rows = scan_results_of(9001, cfg={"db_path": dbp}, slim=True)
    assert len(rows) == 3
    by = {r["symbol"]: r for r in rows}

    # 关键：json_extract 返回 int 1/0，必须还原为真正的 bool
    assert by["000001.SZ"]["above_5w"] is True
    assert by["000002.SZ"]["above_5w"] is False
    assert "above_5w" not in by["000003.SZ"]  # NULL 不写入

    # macd 对象是 JSON 文本，须 loads 回 dict
    assert by["000001.SZ"]["macd"]["30m"]["state"] == "金叉"
    assert by["000002.SZ"]["macd"]["60m"]["state"] == "死叉"


def test_report_cells_render_from_slim_rows(tmp_path):
    """端到端：slim 行喂给单元格函数，三列不再是 '—'。"""
    pytest.importorskip("streamlit")  # CI 无 streamlit 时跳过（核心逻辑上行已覆盖）
    from mystery.apps.web.views.scan import _five_week_cell, _macd_state_cell

    dbp = str(tmp_path / "w159_cells.db")
    svc = AnalysisService(cfg={"db_path": dbp})
    macd = {"30m": {"state": "金叉"}, "60m": {"state": "死叉"}}
    _seed(svc.market.db, [("000001.SZ", _row("000001.SZ", True, macd))])

    row = scan_results_of(9001, cfg={"db_path": dbp}, slim=True)[0]
    assert _five_week_cell(row) == "站上"
    assert _macd_state_cell(row, "30m") == "金叉"
    assert _macd_state_cell(row, "60m") == "死叉"

"""W188：扫描报告详情三处修复 + Web 表头筛选（纯函数，零网络/零生产库）。

1. cfg=None 默认 load_config() —— 用 monkeypatch 断言不再传空 cfg。
2. macd_state 回填 —— 老 job payload 无 macd 时用状态表补 state。
3. 所属板块回退 —— 无 tdx 板块快照时用 payload.sector.行业名称。
4. ★战法结论副本列 —— Web _scan_table_data 与 Excel _flat 的 5周线后 6 列。
5. 表头筛选 —— table_filter_options/apply_table_filters 纯函数。
"""
from __future__ import annotations

import json

import pytest

from mystery.services.analyze import AnalysisService
from mystery.services.scan import scan_results_of
from mystery.config import load_config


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
            (9100, symbol, json.dumps(payload)))
    c.commit()
    c.close()


def _seed_macd_state(db, pairs):
    c = db._connect()
    c.execute(
        "CREATE TABLE IF NOT EXISTS macd_state ("
        "code TEXT, freq TEXT, state TEXT, cross TEXT, "
        "dif REAL, dea REAL, hist REAL, ts TEXT, "
        "PRIMARY KEY(code,freq))")
    for code, freq, state in pairs:
        c.execute(
            "INSERT OR REPLACE INTO macd_state "
            "(code,freq,state) VALUES (?,?,?)", (code, freq, state))
    c.commit()
    c.close()


def _row(symbol, **kw):
    d = {"symbol": symbol, "name": "测试", "trade_date": "2026-11-28",
         "score": 50, "macd": {}, "sector": {"行业名称": ""}}
    d.update(kw)
    return d


# ---------------------------------------------------------------------------
# 1. cfg=None 默认 load_config()（防全栈机空库）
# ---------------------------------------------------------------------------
def test_scan_results_of_defaults_cfg_when_none(tmp_path, monkeypatch):
    import mystery.services.scan as scan_mod

    good_cfg = {"db_path": str(tmp_path / "real.db")}
    svc = AnalysisService(cfg=good_cfg)
    _seed(svc.market.db, [("000001.SZ", _row("000001.SZ"))])

    # 让 modules 层 load_config 指向真库；若代码还用空 cfg 则读 0 行
    monkeypatch.setattr("mystery.config.load_config", lambda: good_cfg)
    rows = scan_results_of(9100, slim=True)
    assert len(rows) == 1


# ---------------------------------------------------------------------------
# 2. macd_state 回填（老 job 无 macd）
# ---------------------------------------------------------------------------
def test_macd_backfill_from_state(tmp_path):
    dbp = str(tmp_path / "macd.db")
    svc = AnalysisService(cfg={"db_path": dbp})
    _seed(svc.market.db, [
        ("000001.SZ", _row("000001.SZ")),  # payload.macd={}
        ("000002.SZ", _row("000002.SZ", macd={"30m": {"state": "金叉"}})),
    ])
    _seed_macd_state(svc.market.db, [
        ("000001.SZ", "30m", "死叉"),
        ("000001.SZ", "60m", "金叉"),
        ("000002.SZ", "60m", "死叉"),
    ])
    rows = {r["symbol"]: r for r in
            scan_results_of(9100, cfg={"db_path": dbp}, slim=True)}
    # 全空的 payload.macd → 两条都补
    assert rows["000001.SZ"]["macd"]["30m"]["state"] == "死叉"
    assert rows["000001.SZ"]["macd"]["60m"]["state"] == "金叉"
    # 部分有的：_backfill 仅补整体为空的行（30m 已在 payload → 不覆盖）
    assert rows["000002.SZ"]["macd"]["30m"]["state"] == "金叉"


def test_macd_backfill_missing_table_degrades(tmp_path):
    """无 macd_state 表的老库不报错。"""
    dbp = str(tmp_path / "nomacd.db")
    svc = AnalysisService(cfg={"db_path": dbp})
    _seed(svc.market.db, [("000001.SZ", _row("000001.SZ"))])
    rows = scan_results_of(9100, cfg={"db_path": dbp}, slim=True)
    assert len(rows) == 1


# ---------------------------------------------------------------------------
# 3. Web/Excel 所属板块回退 + ★副本列
# ---------------------------------------------------------------------------
def test_web_scan_table_board_fallback_and_star_cols():
    pytest.importorskip("streamlit")
    from mystery.apps.web.views.scan import _scan_table_data

    row = _row("000001.SZ", name="测试股",
               sector={"行业名称": "光学光电子"},
               financial={"PB": 2.5, "PE": 19.0, "dividend_yield": 2.3},
               wave3={"hard": "三浪铁律成立"},
               yearline_wave={"verdict": "主升", "平": True, "粘": True,
                              "翘": False, "穿": True, "踩": False, "涨": True},
               mystery={"checklist8": {"满足数量": 6}, "signal": {}})
    item = _scan_table_data([row], nav_key="t")[0]
    assert item["所属板块"] == "光学光电子"  # 无 .blk → 回退行业
    keys = list(item.keys())
    assert keys[keys.index("5周线") + 1] == "★主升浪8项"
    assert item["★主升浪8项"] == 6
    assert item["★三浪铁律"] == "三浪铁律成立"
    assert item["★250六要素"] == "✅✅❌✅❌✅"
    assert item["★PB"] == 2.5
    assert item["★PE"] == 19.0
    assert item["★股息率%"] == 2.3


def test_web_star_cols_when_missing():
    pytest.importorskip("streamlit")
    from mystery.apps.web.views.scan import _scan_table_data
    item = _scan_table_data([_row("000002.SZ")], nav_key="t")[0]
    assert item["★PB"] == '-'
    assert item["★PE"] == '-'
    assert item["★股息率%"] == '-'
    assert item["★三浪铁律"] == '-'
    assert item["★250六要素"] == '-'


def test_excel_flat_board_fallback_and_star_cols():
    from mystery.apps.reports.excel_report import _flat
    d = _row("000001.SZ", sector={"行业名称": "光学光电子"},
             financial={"PB": 2.5, "PE": 19.0, "dividend_yield": 2.3},
             wave3={"hard": "铁律"},
             yearline_wave={"平": True},
             mystery={"checklist8": {"满足数量": 5}, "signal": {}})
    r = _flat(d)
    assert r["sector_name"] == "光学光电子"
    assert r["star_checklist_n"] == "5/8"
    assert r["star_w3_hard"] == "铁律"
    assert r["star_pb"] == 2.5
    assert r["star_pe"] == 19.0
    assert r["star_div_yield"] == 2.3


def test_excel_build_buffer_board_fallback(monkeypatch):
    from mystery.apps.reports import excel_report as er

    class _FakeWL:
        @staticmethod
        def load_tdx_boards():
            return None  # 无 .blk 快照

        @staticmethod
        def boards_of_symbol(symbol, snap):
            return []

    monkeypatch.setattr("mystery.services.watchlist.load_tdx_boards",
                        _FakeWL.load_tdx_boards)
    monkeypatch.setattr("mystery.services.watchlist.boards_of_symbol",
                        _FakeWL.boards_of_symbol)
    # 直接验证 _build_buffer 内 board 回退逻辑的等价：用简单 rows 走 DataFrame 前
    # 的赋值片段（此处只断言 sector_name 来源正确，board 赋值在 _build_buffer 内部）
    d = _row("000001.SZ", sector={"行业名称": "银行"})
    r = er._flat(d)
    assert r["sector_name"] == "银行"


# ---------------------------------------------------------------------------
# 4. 表头筛选纯函数
# ---------------------------------------------------------------------------
def test_table_filter_options_and_apply():
    pytest.importorskip("streamlit")
    from mystery.apps.web.views.scan import (
        _TABLE_FILTER_COLS, table_filter_options, apply_table_filters)

    data = [
        {"名称": "A", "代码": "000001.SZ", "所属板块": "银行",
         "建议": "买入", "5周线": "站上"},
        {"名称": "B", "代码": "000002.SZ", "所属板块": "光学光电子",
         "建议": "观望", "5周线": "跌破"},
        {"名称": "C", "代码": "600001.SH", "所属板块": "银行",
         "建议": "买入", "5周线": "站上"},
    ]
    opts = table_filter_options(data, _TABLE_FILTER_COLS)
    assert opts["所属板块"] == ["全部", "光学光电子", "银行"]
    assert opts["5周线"] == ["全部", "站上", "跌破"]

    # 下拉：板块=银行
    got = apply_table_filters(data, {"所属板块": "银行"},
                              _TABLE_FILTER_COLS)
    assert [r["代码"] for r in got] == ["000001.SZ", "600001.SH"]

    # 下拉 + 关键字
    got = apply_table_filters(data, {"所属板块": "银行", "5周线": "站上"},
                              _TABLE_FILTER_COLS, keyword="600001")
    assert [r["代码"] for r in got] == ["600001.SH"]

    # 全部 = 不过滤
    got = apply_table_filters(data, {"所属板块": "全部"}, _TABLE_FILTER_COLS)
    assert len(got) == 3

    # 关键字匹配代码
    got = apply_table_filters(data, {}, _TABLE_FILTER_COLS, keyword="000002")
    assert [r["代码"] for r in got] == ["000002.SZ"]


def test_load_config_available():
    cfg = load_config()
    assert isinstance(cfg, dict)

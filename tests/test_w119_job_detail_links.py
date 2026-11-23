"""W119：扫描任务「详情链接 + Excel 报告」（详情不在当前页加载）专项测试。

覆盖纯函数：
- _sig_key_to_service：详情链接 sig key -> (service signal, 是否大盘六门闩展示层过滤)
- job_detail_url：构造新标签页直达 URL（scan_job/sig/at token，URL 编码）
- job_list_table_rows：_recent_jobs 的 10 元组 -> 精简表格行（含老库 6 元组兜底）
- SCAN_SIG_OPTIONS/_SIGNAL_TO_LABEL 一致性

Web 渲染函数依赖 streamlit，仅本机运行；这里只测纯函数，CI 无 streamlit 时不 import web 模块也能测（这些纯函数定义在 scan.py 顶部，import 时需 streamlit，故整体 importorskip）。
"""
from __future__ import annotations

import os
import sys

import pytest

pytest.importorskip("streamlit")

ROOT = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
if ROOT not in sys.path:
    sys.path.insert(0, ROOT)


def _mod():
    import mystery.apps.web.views.scan as m
    return m


# ---------------------------------------------------------------------------
# 信号 key 映射
# ---------------------------------------------------------------------------
def test_sig_key_to_service_all():
    m = _mod()
    assert m._sig_key_to_service("") == (None, False)
    assert m._sig_key_to_service(None) == (None, False)
    assert m._sig_key_to_service("true_resonance") == ("true_resonance", False)
    assert m._sig_key_to_service("vap_atr") == ("vap_atr", False)
    assert m._sig_key_to_service("chip_low") == ("chip_low", False)


def test_sig_key_to_service_market_mismatch():
    m = _mod()
    assert m._sig_key_to_service("__market_mismatch__") == (None, True)


def test_sig_key_to_service_unknown_falls_back():
    m = _mod()
    assert m._sig_key_to_service("not_a_real_signal") == (None, False)


def test_sig_options_bijection():
    m = _mod()
    opts = m.SCAN_SIG_OPTIONS
    assert opts["全部"] is None
    assert opts["仅大盘不匹配"] == "__market_mismatch__"
    # label <-> key 反查无歧义（None 只出现一次）
    keys = [v for v in opts.values() if v is not None]
    assert len(keys) == len(set(keys))
    for label, key in opts.items():
        if key is not None:
            assert m._SIGNAL_TO_LABEL[key] == label


# ---------------------------------------------------------------------------
# 详情 URL 构造
# ---------------------------------------------------------------------------
def test_job_detail_url_basic():
    m = _mod()
    assert m.job_detail_url(42) == "?scan_job=42"


def test_job_detail_url_with_sig_and_token():
    m = _mod()
    url = m.job_detail_url(42, at_tok="a.b.c", sig_key="true_resonance")
    assert url.startswith("?scan_job=42&sig=true_resonance&at=")
    assert "at=a.b.c" in url


def test_job_detail_url_encodes_token_and_sig():
    m = _mod()
    url = m.job_detail_url(7, at_tok="x+y/z=", sig_key="__market_mismatch__")
    # 特殊字符被编码，不破坏 query
    assert "+" not in url.split("at=")[1]
    assert "/" not in url.split("at=")[1]
    assert "sig=__market_mismatch__" in url


# ---------------------------------------------------------------------------
# 精简任务表格行
# ---------------------------------------------------------------------------
def _job_tuple():
    # (id, trade_date, started_at, n_ok, n_fail, scan_type, scope,
    #  duration_sec, wave3_enabled, universe_n)
    return (12, "2026-11-21", "2026-11-21 09:30:00", 100, 2, "market",
            "market", 88.56, 1, 5579)


def test_job_list_table_rows_full():
    m = _mod()
    rows = m.job_list_table_rows([_job_tuple()])
    assert len(rows) == 1
    r = rows[0]
    assert r["job"] == "#12"
    assert r["任务ID"] == 12
    assert r["交易日"] == "2026-11-21"
    assert r["成功"] == 100 and r["失败"] == 2
    assert r["耗时(s)"] == 88.6
    assert r["三浪"] == "开"
    assert r["股票池"] == 5579
    assert r["启动时间"].startswith("2026-11-21 09:30")


def test_job_list_table_rows_old_6tuple():
    m = _mod()
    old = (9, "2026-11-20", "2026-11-20 10:00:00", 50, 0, "watchlist")
    rows = m.job_list_table_rows([old])
    r = rows[0]
    assert r["范围"]  # 用 scan_type 兜底，非空
    assert r["耗时(s)"] == "—"
    assert r["三浪"] == "关"
    assert r["股票池"] == "—"


def test_job_list_table_rows_none_fields():
    m = _mod()
    j = (1, None, None, None, None, "market", "", None, 0, None)
    r = m.job_list_table_rows([j])[0]
    assert r["交易日"] == "—"
    assert r["耗时(s)"] == "—"
    assert r["启动时间"] == "—"


# ---------------------------------------------------------------------------
# AppTest：详情页与新标签派发真实渲染无异常（integration，需生产库 + streamlit）
# ---------------------------------------------------------------------------
def _apptest():
    from pathlib import Path
    from streamlit.testing.v1 import AppTest
    app = str(Path(ROOT) / "mystery/apps/web/app.py")
    if not os.environ.get("MYSTERY_DB_PATH"):
        os.environ["MYSTERY_DB_PATH"] = str(
            Path(ROOT).parent / "data/db/mystery_cache.db")
    at = AppTest.from_file(app, default_timeout=120)
    return at


@pytest.mark.integration
def test_scan_page_shows_job_list_table():
    """全市场扫描页渲染精简任务表格（含「查看详情/下载Excel」），无内联大表异常。"""
    at = _apptest()
    return_dir = __import__("mystery.apps.web.auth", fromlist=["load_credential"])
    if return_dir.load_credential() is not None:
        at.session_state["_auth_ok"] = True
    at.run()
    at.sidebar.radio[0].set_value("全市场扫描")
    at.run()
    assert len(at.exception) == 0, [str(e) for e in at.exception]
    # 任务表格里有「查看详情↗」新标签链接
    md = " ".join(m.value for m in at.markdown)
    assert "查看详情" in md or "最近扫描任务" in md


@pytest.mark.integration
def test_job_detail_page_renders_via_query():
    """?scan_job=<最新job> 直达详情页渲染无异常。"""
    at = _apptest()
    return_dir = __import__("mystery.apps.web.auth", fromlist=["load_credential"])
    if return_dir.load_credential() is not None:
        at.session_state["_auth_ok"] = True
    # 取一个真实 job id（无任务时跳过）——直接读 sqlite，避免 AppTest 后子模块名冲突
    import sqlite3
    db = os.environ["MYSTERY_DB_PATH"]
    if not os.path.exists(db):
        pytest.skip("无生产库，跳过详情页渲染测试")
    conn = sqlite3.connect(db)
    try:
        row = conn.execute("SELECT id FROM scan_jobs ORDER BY id DESC LIMIT 1").fetchone()
    finally:
        conn.close()
    if not row:
        pytest.skip("无扫描任务，跳过详情页渲染测试")
    at.query_params["scan_job"] = str(row[0])
    at.run()
    assert len(at.exception) == 0, [str(e) for e in at.exception]

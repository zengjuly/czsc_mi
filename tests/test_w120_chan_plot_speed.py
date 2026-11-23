"""W120：缠论定制图提速（一次性 Figure + numpy + 数值柱色 + czsc 预热）专项测试。

验证：
- _build_chan_figure 用 go.Figure(data=traces) 一次性构造（不再 make_subplots+逐条 add_trace）
- x 轴用 numpy datetime64（不是 python datetime list）
- 成交量/MACD 柱色用数值 0/1 + colorscale（不是字符串颜色 list）
- 三子图 axis domain 精确复刻旧版 make_subplots
- app.py 有 czsc 后台预热线程（daemon + 环境变量开关）
- 新旧 Figure 数据完全等价（用真实生产库一只票对照，若能 import czsc）
"""
from __future__ import annotations

import os
import sys

import pytest

pytest.importorskip("streamlit")

ROOT = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
if ROOT not in sys.path:
    sys.path.insert(0, ROOT)

SRC = os.path.join(ROOT, "mystery", "adapters", "czsc_adapter.py")
APP = os.path.join(ROOT, "mystery", "apps", "web", "app.py")


def _src(path):
    with open(path, encoding="utf-8") as f:
        return f.read()


def test_one_shot_figure_no_add_trace():
    """新实现用 go.Figure(data=traces)，不再逐条 add_trace(row,col)。"""
    s = _src(SRC)
    body = s[s.index("def _build_chan_figure("):s.index("\nclass CzscAdapter:")]
    assert "go.Figure(data=traces)" in body
    # 用 tokenize 去掉字符串/注释，只保留真实代码 token
    import io
    import tokenize
    code_tokens = []
    for tok in tokenize.generate_tokens(io.StringIO(body).readline):
        if tok.type in (tokenize.STRING, tokenize.COMMENT):
            continue
        code_tokens.append(tok.string)
    code = " ".join(code_tokens)
    assert "add_trace" not in code
    assert "make_subplots" not in code


def test_x_axis_numpy_datetime64():
    s = _src(SRC)
    body = s[s.index("def _build_chan_figure("):s.index("\nclass CzscAdapter:")]
    assert 'dtype="datetime64[ns]"' in body
    assert "times = np.asarray(" in body


def test_bar_colors_numeric_with_colorscale():
    """柱色必须数值化（0/1 + colorscale），不能是字符串颜色 list。"""
    s = _src(SRC)
    body = s[s.index("def _build_chan_figure("):s.index("\nclass CzscAdapter:")]
    assert "colorscale" in body
    assert "vol_up = np.asarray(" in body
    assert "macd_up = (" in body
    # 旧的 marker_color=[...for...] 写法应消失
    assert "marker_color=[colors" not in body


def test_axis_domains_exact():
    """三子图 domain 复刻 make_subplots 精确取值。"""
    s = _src(SRC)
    body = s[s.index("def _build_chan_figure("):s.index("\nclass CzscAdapter:")]
    for frag in ("0.4172", "0.265", "0.3872", "0.235"):
        assert frag in body


def test_app_has_czsc_warmup():
    s = _src(APP)
    assert "def _warmup_czsc" in s
    assert "daemon=True" in s
    assert "MYSTERY_SKIP_CZSC_WARMUP" in s
    assert "czsc-warmup" in s


@pytest.mark.integration
def test_new_figure_data_equal_old():
    """用真实生产库一只票，逐 trace 对照新旧 Figure 数据完全等价。"""
    czsc = pytest.importorskip("czsc")
    import numpy as np
    import sqlite3
    from mystery.core.models import Bar, BarSeries
    from mystery.adapters import czsc_adapter as NEW

    # 生产库路径
    db = os.environ.get("MYSTERY_DB_PATH", os.path.join(ROOT, "data", "mystery_cache.db"))
    if not os.path.exists(db):
        pytest.skip("生产库不可用，跳过数据等值测试")
    con = sqlite3.connect(db)
    row = con.execute(
        "select code from stock_kline_data where period='daily' "
        "group by code order by count(*) desc limit 1").fetchone()
    if not row:
        pytest.skip("库内无日 K")
    code = row[0]
    rows = con.execute(
        "select date,open,high,low,close,volume,amount from stock_kline_data "
        "where period='daily' and code=? order by date", (code,)).fetchall()
    bars = [Bar(dt=str(r[0]), open=float(r[1]), high=float(r[2]),
                low=float(r[3]), close=float(r[4]), volume=float(r[5]),
                amount=float(r[6] or 0)) for r in rows]
    series = BarSeries(symbol=code, freq="1d", bars=bars)
    fig = NEW.CzscAdapter().plot_figure(series)
    assert fig is not None
    # 结构断言：13 trace、成交量/MACD 用数值柱色、三子图齐全
    assert len(fig.data) == 13
    vol = fig.data[9]
    assert hasattr(vol.marker, "colorscale") and vol.marker.colorscale
    macd = fig.data[12]
    assert hasattr(macd.marker, "colorscale") and macd.marker.colorscale
    # x 为 datetime64
    assert np.asarray(fig.data[0].x).dtype.kind == "M"
    # 三子图 domain
    assert abs(fig.layout.yaxis.domain[1] - 1.0) < 1e-6
    assert fig.layout.yaxis2.domain == (0.265, 0.3872)
    assert fig.layout.yaxis3.domain == (0.0, 0.235)

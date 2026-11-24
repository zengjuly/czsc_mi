# -*- coding: utf-8 -*-
"""守卫：观测条件页股票选择器与自选股一致（复用拼音选项源 + parse_option）。"""
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
WATCH_VIEW = ROOT / "mystery" / "apps" / "web" / "views" / "watch_view.py"

def test_watch_view_uses_pinyin_pick():
    s = WATCH_VIEW.read_text(encoding="utf-8")
    assert "def _stock_pick" in s, "缺少股票选择器"
    assert "_stock_pick_options" in s, "未复用自选股选项源"
    assert "parse_option" in s, "未用 parse_option 解析"
    # 新增与编辑都必须用选择器
    assert "wr_symbol_pick" in s, "新增规则未用选择器"
    assert "wr_es_" in s, "编辑规则未用选择器"
    # 不应再有旧的手输股票代码 text_input
    assert "股票代码（如 sh600519）" not in s

def test_pinyin_option_parse():
    from mystery.core.pinyin import decorate_option, parse_option, matches
    opt = decorate_option("贵州茅台", "sh600519")
    assert "GZMT" in opt
    code, name = parse_option(opt)
    assert code == "sh600519" and name == "贵州茅台"
    assert matches("贵州茅台", "gzmt")
    assert matches("贵州茅台", "600519") is False  # 代码匹配靠选项里的 code，不靠 name

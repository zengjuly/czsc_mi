"""W193 专项：三振「除大盘外全满足」筛选口径。

口径（用户拍板：大盘两道门闩都排除，且不排除真三振）::
    评分达标 ✓ 且 资金活跃 ✓ 且 行业向上 ✓ 且 个股严格腿 ✓
大盘两道（market_up / market_not_high）不参与筛选。
纯展示过滤，不改判信号、不写库、不动 RULE_VER。
"""
from __future__ import annotations

import os
import sys

import pytest

HERE = os.path.dirname(os.path.abspath(__file__))
ROOT = os.path.dirname(HERE)
if ROOT not in sys.path:
    sys.path.insert(0, ROOT)


def _resonance(*, strict=True, industry=True, market_up=False,
               position="低位", gate="hard", capital=True,
               score=90.0, thr=85.0):
    return {
        "个股趋势": strict, "行业趋势": industry, "大盘趋势": market_up,
        "共振评分": score, "资金活跃": capital, "大盘位置": position,
        "真三振": False, "个股严格腿": strict,
        "共振口径": {"大盘口径": "ma", "真三振阈值": thr, "高位风控": gate},
    }


def _stock(symbol, *, true_resonance=False, is_index=False, **kw):
    return {"symbol": symbol, "name": symbol, "is_index": is_index,
            "true_resonance": true_resonance,
            "mystery": {"resonance": _resonance(**kw)}}


@pytest.fixture
def m():
    import mystery.apps.reports.resonance_diag as mod
    return mod


def test_four_gates_ok_market_down_matches(m):
    """四道全过、大盘向下 → 匹配。"""
    d = _stock("A", market_up=False, position="低位")
    assert m.all_but_market([d]) == [d]


def test_true_resonance_not_excluded(m):
    """大盘也满足的真三振 → 仍匹配（用户选择不排除）。"""
    d = _stock("B", market_up=True, position="低位", true_resonance=True)
    assert m.all_but_market([d]) == [d]


def test_high_position_hard_still_matches(m):
    """大盘高位 hard 否决，但四道全过 → 匹配（大盘门闩不参与）。"""
    d = _stock("C", market_up=True, position="高位", gate="hard")
    assert m.all_but_market([d]) == [d]


@pytest.mark.parametrize("kw", [
    {"score": 70.0},          # 评分不达标
    {"capital": False},       # 资金不活跃
    {"industry": False},      # 行业向下
    {"strict": False},        # 个股严格腿未过
])
def test_any_gate_fails_not_matched(m, kw):
    """四道门闩任一不满足 → 不匹配。"""
    d = _stock("X", market_up=False, **kw)
    assert m.all_but_market([d]) == []


def test_missing_resonance_not_fabricated(m):
    """缺 resonance → 门闩全 None，不伪造凑数。"""
    assert m.all_but_market([{"symbol": "H", "mystery": {}}]) == []
    assert m.all_but_market([{}]) == []


def test_index_rows_excluded(m):
    d = _stock("IDX", is_index=True)
    assert m.all_but_market([d]) == []


def test_mixed_pool_keeps_only_qualified(m):
    hit1 = _stock("H1", market_up=False)
    hit2 = _stock("H2", market_up=True, position="低位", true_resonance=True)
    miss1 = _stock("M1", strict=False)
    miss2 = _stock("M2", capital=False)
    miss3 = _stock("M3", score=50.0)
    out = m.all_but_market([miss1, hit1, miss2, hit2, miss3])
    assert [d["symbol"] for d in out] == ["H1", "H2"]


def test_web_option_and_filter_wiring():
    """Web 扫描页含「除大盘外全满足」选项并接上展示层过滤。"""
    scan_py = os.path.join(ROOT, "mystery/apps/web/views/scan.py")
    with open(scan_py, encoding="utf-8") as f:
        src = f.read()
    assert '"除大盘外全满足": "__all_but_market__"' in src
    assert 'sig_key == "__all_but_market__"' in src
    assert 'all_but_market(rows)' in src


def test_sig_key_to_service_maps_display_filter():
    """_sig_key_to_service 把新 key 也识别为展示层过滤，且不破坏旧 key。"""
    # 源码级断言，避免在无 streamlit 环境 import 失败
    with open(os.path.join(ROOT, "mystery/apps/web/views/scan.py"),
              encoding="utf-8") as f:
        src = f.read()
    assert '"__market_mismatch__", "__all_but_market__"' in src

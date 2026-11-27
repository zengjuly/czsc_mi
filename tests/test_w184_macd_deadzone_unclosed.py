"""W184 测试：MACD 粘合死区 + 剔除盘中未完结 bar。

修复 TCL中环 60m 假金叉：盘中残缺 bar（vol 2495）让 DIF 瞬间翻正
+0.0025 触发"死叉→金叉"误报。方案：①剔除 dt 晚于 now 的 bar；
②DIF/DEA 差值落死区时判「粘合」、不报交叉。

纯 stdlib，不依赖行情源/生产库。
"""
import sys
from datetime import datetime
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
sys.path.insert(0, str(ROOT))

from mystery.core.macd import macd  # noqa: E402
import mystery.services.minute_macd as mm_mod  # noqa: E402


# ---------------- 死区默认兼容 ----------------
def test_deadzone_default_off_keeps_legacy():
    """默认参数下死区关闭，行为与旧版一致（临界金叉仍报）。"""
    up = [100 + i * 0.1 for i in range(60)]
    r_on = macd(up)  # 默认
    r_off = macd(up, deadzone_abs=0, deadzone_rel=0)
    assert r_on == r_off
    assert r_on["state"] in ("金叉", "死叉")


def test_deadzone_filters_micro_cross():
    """构造 DIF/DEA 差值极小的序列：开启死区后判粘合、不报交叉。"""
    # 缓慢上升的平滑序列末尾微调，使 DIF≈DEA（差值远小于阈值）
    closes = [100.0] * 30 + [100.0 + 0.01 * i for i in range(30)]
    r_no = macd(closes, deadzone_abs=0, deadzone_rel=0)
    r_yes = macd(closes, deadzone_abs=0.01, deadzone_rel=0.02)
    diff = abs(r_yes["dif"] - r_yes["dea"])
    assert diff < 0.01  # 确实落在死区
    assert r_yes["state"] == "粘合"
    assert r_yes["cross"] is None
    # 关闭死区时按原逻辑判金叉/死叉（不应是粘合，除非恰好相等）
    assert r_no["state"] in ("金叉", "死叉")


def test_deadzone_relative_scales_with_price():
    """相对比例：高价股即使绝对差值 >0.01 也可能落在死区。"""
    closes = [10000.0] * 30 + [10000.0 + 2.0 * i for i in range(30)]
    r = macd(closes, deadzone_abs=0.01, deadzone_rel=0.02)
    thr = 0.02 * max(abs(r["dif"]), abs(r["dea"]))
    if abs(r["dif"] - r["dea"]) < thr:
        assert r["state"] == "粘合"


def test_deadzone_keeps_real_cross():
    """强趋势末端急拉的真实交叉不被死区屏蔽（差值远大于阈值）。"""
    # 长期横盘后最后几根急拉，DIF 快速上穿 DEA、差值显著
    closes = [100.0] * 50 + [100 + 3 * (i + 1) for i in range(10)]
    r = macd(closes, deadzone_abs=0.01, deadzone_rel=0.02)
    diff = r["dif"] - r["dea"]
    assert diff > 0.01  # 确认差值超出死区
    # 核心：超出死区的真实多头不被误判为「粘合」
    assert r["state"] == "金叉"


# ---------------- 剔除未完结 bar ----------------
def test_drop_unclosed_bar_basic():
    now = datetime(2026, 11, 27, 10, 31)
    bars = [
        {"dt": "2026-11-27 10:00", "close": 7.4},
        {"dt": "2026-11-27 10:30", "close": 7.36},
        {"dt": "2026-11-27 11:00", "close": 7.38},   # 未完结（盘中残缺）
        {"dt": "2026-11-27 11:30", "close": 7.41},   # 未完结
    ]
    kept = mm_mod._drop_unclosed_bar(bars, now=now)
    assert [b["dt"] for b in kept] == [
        "2026-11-27 10:00", "2026-11-27 10:30"]


def test_drop_unclosed_bar_after_close_keeps_all():
    """收盘后所有 bar 的 dt 已过去，全部保留。"""
    now = datetime(2026, 11, 27, 15, 30)
    bars = [
        {"dt": "2026-11-27 14:30", "close": 7.4},
        {"dt": "2026-11-27 15:00", "close": 7.38},
    ]
    kept = mm_mod._drop_unclosed_bar(bars, now=now)
    assert len(kept) == 2


def test_drop_unclosed_bar_midday_break():
    """午休（11:35-13:00）：11:30 bar 已收盘定稿，应保留。"""
    now = datetime(2026, 11, 27, 12, 0)
    bars = [
        {"dt": "2026-11-27 11:00", "close": 7.4},
        {"dt": "2026-11-27 11:30", "close": 7.48},
    ]
    kept = mm_mod._drop_unclosed_bar(bars, now=now)
    assert len(kept) == 2


def test_drop_unclosed_bar_bad_dt_no_overdrop():
    """时间格式异常时不过度剔除。"""
    now = datetime(2026, 11, 27, 10, 31)
    bars = [{"dt": "bad", "close": 7.4}]
    assert len(mm_mod._drop_unclosed_bar(bars, now=now)) == 1

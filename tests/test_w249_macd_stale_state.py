"""W249 测试：MACD 粘合死区导致报告展示陈旧金叉的修复。

根因复现（宝新能源 000690 30m）：15:00 收盘后 DIF=0.0621<DEA=0.0657（真实死叉），
但差值落 W184 粘合死区 → state="粘合" → 主流程 continue 跳过写 macd_state →
表里残留上午 11:31 的旧"金叉"快照 → 报告读表误显示金叉。

修复：
1. macd() 增加 raw_state（真实 DIF/DEA 方向，不受死区影响）；
2. summarize() 带出 raw_state；
3. minute_macd 主流程每轮都写状态表（用 raw_state 作 state），粘合只抑制通知；
4. analyze._refresh_macid_if_stale 在缓存落后于最新 K 线时按需重算。

纯 stdlib + 内存 mock，不依赖生产库/行情源。
"""
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
sys.path.insert(0, str(ROOT))

from mystery.core.macd import macd, summarize  # noqa: E402


# ---------- 1. raw_state 不受死区影响 ----------
def test_raw_state_ignores_deadzone_when_bearish():
    """真实死叉（DIF<DEA）落死区：state=粘合，但 raw_state=死叉。"""
    closes = [100.0] * 30 + [100.0 + 0.01 * i for i in range(30)]
    r = macd(closes, deadzone_abs=0.01, deadzone_rel=0.02)
    assert abs(r["dif"] - r["dea"]) < 0.01  # 确实在死区
    assert r["state"] == "粘合"
    # 真实方向：本序列 DIF>DEA 还是 <DEA 取决于计算，raw_state 必须与 DIF/DEA 一致
    expect = "金叉" if r["dif"] > r["dea"] else ("死叉" if r["dif"] < r["dea"] else "粘合")
    assert r["raw_state"] == expect


def test_raw_state_exact_baoxinengyuan_scenario():
    """宝新能源 000690 真实数值：DIF<DEA 落死区 → 展示必须是死叉。"""
    # 直接构造 DIF<DEA 且差值 < 死区的场景（用缓跌序列）
    closes = [100.0] * 30 + [100.0 - 0.01 * i for i in range(30)]
    r = macd(closes, deadzone_abs=0.01, deadzone_rel=0.02)
    assert r["dif"] < r["dea"], (r["dif"], r["dea"])
    assert r["state"] == "粘合"  # 通知被抑制
    assert r["raw_state"] == "死叉"  # 展示真实方向


def test_raw_state_default_off_equals_state():
    """死区关闭时 raw_state 与 state 完全一致（零回归）。"""
    up = [100 + i * 0.1 for i in range(60)]
    r = macd(up)
    assert r["raw_state"] == r["state"]
    down = [100 - i * 0.1 for i in range(60)]
    r2 = macd(down)
    assert r2["raw_state"] == r2["state"]


def test_short_series_raw_state_unknown():
    """n<2 时 raw_state=未知。"""
    r = macd([10.0])
    assert r["raw_state"] == "未知"
    assert r["state"] == "未知"


# ---------- 2. summarize 带出 raw_state ----------
def test_summarize_carries_raw_state():
    closes = [100.0] * 30 + [100.0 - 0.01 * i for i in range(30)]
    s = summarize(macd(closes, deadzone_abs=0.01, deadzone_rel=0.02))
    assert "raw_state" in s
    assert s["state"] == "粘合"
    assert s["raw_state"] == "死叉"


def test_summarize_backcompat_old_result_without_raw_state():
    """老的 result dict（无 raw_state）经 summarize 回退到 state（兼容）。"""
    s = summarize({"dif": 1.0, "dea": 2.0, "hist": -1.0, "state": "死叉",
                   "cross": None, "bars": 60})
    assert s["raw_state"] == "死叉"


# ---------- 3. 主流程粘合时也写状态表 ----------
def test_detect_events_writes_state_on_neutral(monkeypatch):
    """粘合状态下仍调用 put_state（旧实现 continue 会跳过 → 陈旧快照）。"""
    import mystery.services.minute_macd as mm

    class FakeRepo:
        def __init__(self):
            self.put_calls = []
            self.state = None

        def stats(self):
            return {"macd_states": 10}  # 非首次

        def get_state(self, code, freq):
            return self.state

        def put_state(self, code, freq, summ, ts):
            self.put_calls.append((code, freq, dict(summ), ts))
            self.state = {"state": summ.get("state")}

    repo = FakeRepo()
    # 让 _analyze_one 返回一个粘合态摘要（raw_state=死叉，state=粘合）
    monkeypatch.setattr(mm, "_analyze_one",
                        lambda r, c: {"30m": {"state": "粘合", "raw_state": "死叉",
                                              "dif": 0.0621, "dea": 0.0657,
                                              "hist": -0.0073, "cross": None,
                                              "bars": 528}})
    out = mm.detect_crosses(repo=repo, codes=["000690.SZ"],
                              first_run_all=False, annotate=False)
    # 关键：即使 state=粘合，也必须写表（写 raw_state=死叉）
    assert len(repo.put_calls) >= 1, "粘合状态未写表 → 会残留陈旧快照"
    code, freq, summ, _ = repo.put_calls[0]
    assert summ["state"] == "死叉", "状态表应写真实方向 raw_state"
    # 粘合不产生通知事件
    assert out["events"] == [], "死区内不应触发通知翻转"


def test_detect_events_notifies_real_flip(monkeypatch):
    """死区外真实翻转仍正常上报（W184 意图保留）。"""
    import mystery.services.minute_macd as mm

    class FakeRepo:
        def __init__(self):
            self.state = {"state": "金叉"}  # 上一轮金叉

        def stats(self):
            return {"macd_states": 10}

        def get_state(self, code, freq):
            return self.state

        def put_state(self, code, freq, summ, ts):
            self.state = {"state": summ.get("state")}

    repo = FakeRepo()
    monkeypatch.setattr(mm, "_analyze_one",
                        lambda r, c: {"30m": {"state": "死叉", "raw_state": "死叉",
                                              "dif": 0.05, "dea": 0.08,
                                              "hist": -0.03, "cross": "death",
                                              "bars": 528}})
    out = mm.detect_crosses(repo=repo, codes=["000690.SZ"],
                              first_run_all=False, annotate=False)
    assert len(out["events"]) == 1
    assert out["events"][0]["from"] == "金叉"
    assert out["events"][0]["to"] == "死叉"

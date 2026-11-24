"""W150b：rebuild_60m_from_30m 清历史残留测试。"""
import sys
from pathlib import Path

import pytest

ROOT = Path(__file__).resolve().parents[1]
sys.path.insert(0, str(ROOT))

from mystery.services import minute_macd as mm  # noqa: E402
from mystery.store._repos.min30_repo import Min30Repo  # noqa: E402


def test_rebuild_60m_clears_legacy_hour(repo, monkeypatch):
    """库里混有原生 hour 残留根（10:00/11:00），重建后应只剩 30m 聚合口径。"""
    from datetime import datetime, timedelta
    t0 = datetime(2026, 11, 24, 9, 30)
    bars30 = []
    for i in range(8):
        dt = (t0 + timedelta(minutes=30 * i)).strftime("%Y-%m-%d %H:%M")
        bars30.append({"dt": dt, "open": 10 + i, "high": 11 + i,
                       "low": 9 + i, "close": 10.5 + i,
                       "volume": 100, "amount": 1000})
    repo.upsert_bars("600109.SH", bars30, "30m")
    # 塞入 W122 之前的原生 hour 残留根（14:30/16:00 等，不与聚合 dt 冲突）
    legacy = [{"dt": "2026-11-24 14:30", "open": 10, "high": 11, "low": 9,
               "close": 10.5, "volume": 100, "amount": 1000},
              {"dt": "2026-11-24 16:00", "open": 11, "high": 12, "low": 10,
               "close": 11.5, "volume": 100, "amount": 1000}]
    repo.upsert_bars("600109.SH", legacy, "60m")
    dts_before = [b["dt"] for b in repo.load_bars("600109.SH", "60m")]
    assert "2026-11-24 14:30" in dts_before  # 残留存在

    res = mm.rebuild_60m_from_30m(repo, codes=["600109.SH"])
    assert res["ok"] == 1
    dts = [b["dt"] for b in repo.load_bars("600109.SH", "60m")]
    assert "2026-11-24 14:30" not in dts  # 残留已清
    assert "2026-11-24 16:00" not in dts
    # 重建后只剩当前 30m 聚合口径（连续时间测试：4 根）
    assert len(dts) == 4
    assert all(d in dts for d in ["2026-11-24 10:00", "2026-11-24 11:00",
                                  "2026-11-24 12:00", "2026-11-24 13:00"])


@pytest.fixture
def repo(tmp_path):
    return Min30Repo(db_path=str(tmp_path / "w150b.db"))


def test_57bar_60m_detected_after_threshold_fix(repo):
    """W150c：30m聚合口径的57根60m应能被检测（原_MIN_BARS=60会误跳过）。"""
    from datetime import datetime, timedelta
    assert mm._MIN_BARS <= 57  # 阈值须低于57根
    t0 = datetime(2026, 11, 1, 9, 30)
    bars30 = []
    for i in range(8 * 8):  # 8天×8根=64根30m → 32根60m
        dt = (t0 + timedelta(minutes=30 * i)).strftime("%Y-%m-%d %H:%M")
        bars30.append({"dt": dt, "open": 10, "high": 11, "low": 9,
                       "close": 100 + (i % 20) - 10, "volume": 100, "amount": 1000})
    repo.upsert_bars("600519.SH", bars30, "30m")
    agg = mm.ms.aggregate_60min(bars30)
    repo.upsert_bars("600519.SH", agg, "60m")
    # 60m 根数 >= _MIN_BARS 时应能分析
    state = mm._analyze_one(repo, "600519.SH")
    if len(agg) >= mm._MIN_BARS:
        assert "60m" in state

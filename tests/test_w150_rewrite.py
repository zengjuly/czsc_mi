"""W150：分钟K线回写窗口修复——防盘中半成品固化 + rebuild 清洗。

纯 stdlib / 临时 sqlite，patch fetch_minute_bars 模拟 API 返回。
"""
import sys
from pathlib import Path

import pytest

ROOT = Path(__file__).resolve().parents[1]
sys.path.insert(0, str(ROOT))

from mystery.services import minute_macd as mm  # noqa: E402
from mystery.store._repos.min30_repo import Min30Repo  # noqa: E402


def _bars(n, base_close=10.0, start="2026-11-24 09:30", step_min=30):
    """构造 n 根升序 30m bar，close 随序号递增。"""
    from datetime import datetime, timedelta
    t0 = datetime.strptime(start, "%Y-%m-%d %H:%M")
    out = []
    for i in range(n):
        dt = (t0 + timedelta(minutes=step_min * i)).strftime("%Y-%m-%d %H:%M")
        c = round(base_close + i * 0.1, 4)
        out.append({"dt": dt, "open": c, "high": c + 0.1, "low": c - 0.1,
                    "close": c, "volume": 100 + i, "amount": 1000 + i})
    return out


@pytest.fixture
def repo(tmp_path):
    return Min30Repo(db_path=str(tmp_path / "w150.db"))


def test_rewrite_overwrites_stale_bar(repo, monkeypatch):
    """盘中写入的半成品 bar（close=8.03），收盘后 API 返回定稿值（7.96），
    回写窗口应把它刷新为 7.96——这是纯增量做不到的。"""
    monkeypatch.setattr(mm, "_REWRITE_TAIL", 20)
    first = _bars(20)
    # 模拟：第 10 根当时是盘中快照 8.03
    stale = [dict(b) for b in first]
    stale[10]["close"] = 8.03
    monkeypatch.setattr(mm.ms, "fetch_minute_bars", lambda *a, **k: stale)
    mm._sync_one(repo, "600109.SH")
    assert repo.load_bars("600109.SH", "30m")[10]["close"] == 8.03

    # 收盘后 API 同一根返回定稿值 7.96
    final = [dict(b) for b in first]
    final[10]["close"] = 7.96
    monkeypatch.setattr(mm.ms, "fetch_minute_bars", lambda *a, **k: final)
    mm._sync_one(repo, "600109.SH")
    assert repo.load_bars("600109.SH", "30m")[10]["close"] == 7.96


def test_rewrite_only_recent_tail(repo, monkeypatch):
    """回写只影响最近 N 根，窗口外的更早历史保持不变。"""
    bars = _bars(40)
    monkeypatch.setattr(mm.ms, "fetch_minute_bars", lambda *a, **k: bars)
    # 先写满 40 根
    monkeypatch.setattr(mm, "_REWRITE_TAIL", 40)
    mm._sync_one(repo, "000001.SZ")
    old_first = repo.load_bars("000001.SZ", "30m")[0]["close"]

    # 现在 API 把第 0 根的值改了，但回写窗口=5，只覆盖最近5根
    bars2 = [dict(b) for b in bars]
    bars2[0]["close"] = 999.0
    monkeypatch.setattr(mm.ms, "fetch_minute_bars", lambda *a, **k: bars2)
    monkeypatch.setattr(mm, "_REWRITE_TAIL", 5)
    mm._sync_one(repo, "000001.SZ")
    loaded = repo.load_bars("000001.SZ", "30m")
    assert loaded[0]["close"] == old_first  # 窗口外未动
    assert loaded[-1]["close"] == bars[-1]["close"]


def test_rewrite_idempotent(repo, monkeypatch):
    """重复同步同样数据不应产生重复行（主键去重）。"""
    monkeypatch.setattr(mm, "_REWRITE_TAIL", 20)
    bars = _bars(20)
    monkeypatch.setattr(mm.ms, "fetch_minute_bars", lambda *a, **k: bars)
    mm._sync_one(repo, "600519.SH")
    n1 = len(repo.load_bars("600519.SH", "30m"))
    mm._sync_one(repo, "600519.SH")
    n2 = len(repo.load_bars("600519.SH", "30m"))
    assert n1 == n2 == 20


def test_rewrite_60m_also_refreshed(repo, monkeypatch):
    """60m 聚合结果也应随回写刷新（避免 60m MACD 漂移）。"""
    monkeypatch.setattr(mm, "_REWRITE_TAIL", 20)
    bars = _bars(20)
    monkeypatch.setattr(mm.ms, "fetch_minute_bars", lambda *a, **k: bars)
    mm._sync_one(repo, "300124.SZ")
    before = [b["close"] for b in repo.load_bars("300124.SZ", "60m")]

    bars2 = [dict(b) for b in bars]
    bars2[-1]["close"] = 50.0  # 末根大改，影响最后一个60m聚合
    monkeypatch.setattr(mm.ms, "fetch_minute_bars", lambda *a, **k: bars2)
    mm._sync_one(repo, "300124.SZ")
    after = [b["close"] for b in repo.load_bars("300124.SZ", "60m")]
    assert after != before
    assert after[-1] != before[-1]


def test_rebuild_overwrites_all(repo, monkeypatch):
    """rebuild_history 应全量覆盖，不依赖 last_dt，跨窗口的旧污染也修掉。"""
    bars = _bars(40)
    # 先污染末根
    polluted = [dict(b) for b in bars]
    polluted[-1]["close"] = 1.11
    monkeypatch.setattr(mm.ms, "fetch_minute_bars", lambda *a, **k: polluted)
    mm._sync_one(repo, "688111.SH")
    assert repo.load_bars("688111.SH", "30m")[-1]["close"] == 1.11

    # rebuild：全量用正确值覆盖
    monkeypatch.setattr(mm.ms, "fetch_minute_bars", lambda *a, **k: bars)
    result = mm.rebuild_history(repo, codes=["688111.SH"])
    assert result["ok"] == 1
    assert repo.load_bars("688111.SH", "30m")[-1]["close"] == bars[-1]["close"]
    assert len(repo.load_bars("688111.SH", "30m")) == 40

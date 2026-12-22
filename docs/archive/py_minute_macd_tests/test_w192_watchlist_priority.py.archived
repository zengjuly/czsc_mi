"""W192：自选股分级（持仓 / 优先级1-3 / 默认9）+ 盘中通知五档分组。

全部为纯函数/in-memory，不依赖 streamlit / 生产 DB / 飞书网络。
"""
import csv
import io

import pytest


# ---------- 数据层：优先级规范化与分档 ----------
def test_norm_priority():
    from mystery.services import watchlist as w
    assert w._norm_priority(1) == 1
    assert w._norm_priority(2) == 2
    assert w._norm_priority(3) == 3
    assert w._norm_priority(9) == 9
    # 非法值回退 9
    for bad in (0, 4, 5, -1, "x", "", None):
        assert w._norm_priority(bad) == 9
    assert w._norm_priority("2") == 2


def test_tier_of():
    """持仓恒为最高挡；非持仓按 priority 分 1/2/3/9。"""
    from mystery.services import watchlist as w
    assert w.tier_of(True, 9) == "held"
    assert w.tier_of(True, 1) == "held"
    assert w.tier_of(False, 1) == "P1"
    assert w.tier_of(False, 2) == "P2"
    assert w.tier_of(False, 3) == "P3"
    assert w.tier_of(False, 9) == "P9"
    assert w.tier_of(False, 5) == "P9"


def test_set_priority_and_maps(tmp_path, monkeypatch):
    from mystery.services import watchlist as w
    f = tmp_path / "watchlist.json"
    monkeypatch.setattr(w, "_DEFAULT_WATCHLIST", str(f))
    w.save_watchlist(["600519.SH", "000001.SZ"])
    w.set_priority("600519.SH", 1)
    w.set_priority("000001.SZ", 3)
    pm = w.load_priority_map()
    assert pm["600519.SH"] == 1
    assert pm["000001.SZ"] == 3
    assert w.priority_of("600519.SH") == 1
    assert w.priority_of("999999.SH") == 9  # 不在自选
    # 不在自选时自动加入
    w.set_priority("300750.SZ", 2)
    assert w.priority_of("300750.SZ") == 2


def test_set_priority_many(tmp_path, monkeypatch):
    from mystery.services import watchlist as w
    f = tmp_path / "watchlist.json"
    monkeypatch.setattr(w, "_DEFAULT_WATCHLIST", str(f))
    w.save_watchlist(["600519.SH", "000001.SZ"])
    n = w.set_priority_many(["600519.SH", "000001.SZ"], 2)
    assert n == 2
    assert set(w.load_priority_map().values()) == {2}
    # 重复设置不变更
    assert w.set_priority_many(["600519.SH"], 2) == 0


def test_held_still_highest(tmp_path, monkeypatch):
    """持仓股即使设了 priority=9，tier 仍为 held。"""
    from mystery.services import watchlist as w
    f = tmp_path / "watchlist.json"
    monkeypatch.setattr(w, "_DEFAULT_WATCHLIST", str(f))
    w.save_watchlist(["600519.SH"])
    w.set_held("600519.SH", held=True)
    w.set_priority("600519.SH", 9)
    items = w.load_watchlist_items()
    it = next(i for i in items if i["symbol"] == "600519.SH")
    assert it["held"] is True and it["priority"] == 9
    assert w.tier_of(it["held"], it["priority"]) == "held"


def test_csv_export_import_roundtrip(tmp_path, monkeypatch):
    """CSV 导出含优先级列，重新导入后级别不丢。"""
    from mystery.services import watchlist as w
    f = tmp_path / "watchlist.json"
    monkeypatch.setattr(w, "_DEFAULT_WATCHLIST", str(f))
    w.save_watchlist(["600519.SH", "000001.SZ"])
    w.set_priority("600519.SH", 1)
    csv_text = w.export_watchlist(fmt="csv")
    assert "优先级" in csv_text.splitlines()[0]
    # 清空后从 CSV 恢复
    w.save_watchlist([])
    r = w.import_watchlist(csv_text, fmt="csv", mode="replace")
    assert r["added"] == 2
    assert w.priority_of("600519.SH") == 1
    assert w.priority_of("000001.SZ") == 9


def test_old_data_default_priority(tmp_path, monkeypatch):
    """旧 watchlist（无 priority 字段）读入后默认 9，不报错。"""
    import json
    from mystery.services import watchlist as w
    f = tmp_path / "watchlist.json"
    monkeypatch.setattr(w, "_DEFAULT_WATCHLIST", str(f))
    f.write_text(json.dumps([{"symbol": "600519.SH", "name": "茅台",
                              "source": "manual", "held": False}],
                            ensure_ascii=False), encoding="utf-8")
    items = w.load_watchlist_items()
    assert items[0]["priority"] == 9


# ---------- 通知层：五档分组 ----------
def _ev(code, freq, to, held=False, priority=9, tier=None, above_5w=False):
    return {"code": code, "name": "", "freq": freq, "to": to,
            "from": "死叉" if to == "金叉" else "金叉",
            "dif": 0.01, "dea": 0.02, "held": held, "priority": priority,
            "tier": tier, "above_5w": above_5w}


def test_notification_five_tiers_order():
    from mystery.services.minute_macd import format_notification
    events = [
        _ev("600519.SH", "30m", "金叉", priority=9, tier="P9"),
        _ev("000001.SZ", "60m", "死叉", priority=1, tier="P1"),
        _ev("300750.SZ", "60m", "金叉", priority=3, tier="P3"),
        _ev("600036.SH", "30m", "死叉", held=True, tier="held"),
        _ev("002594.SZ", "60m", "金叉", priority=2, tier="P2", above_5w=True),
    ]
    text = format_notification(events, first_run=False)
    keys = ["持仓股（最高优先级）", "优先级1", "优先级2", "优先级3", "默认（优先级9）"]
    pos = [text.index(k) for k in keys]
    assert pos == sorted(pos), f"五档顺序错误: {pos}"
    # 强势标记保留
    assert "🔥强势" in text


def test_notification_tier_fallback():
    """无 tier 字段时按 held/priority 兜底分档。"""
    from mystery.services.minute_macd import format_notification
    events = [
        _ev("000001.SZ", "60m", "金叉", priority=1, tier=None),
        _ev("600519.SH", "30m", "死叉", held=True, tier=None),
    ]
    text = format_notification(events, first_run=False)
    assert "持仓股（最高优先级）" in text
    assert "优先级1" in text


def test_notification_within_tier_subgroups():
    """每档内部保留 死叉 / 60分钟金叉 / 30分钟金叉 细分。"""
    from mystery.services.minute_macd import format_notification
    events = [
        _ev("000001.SZ", "60m", "死叉", priority=1, tier="P1"),
        _ev("000002.SZ", "60m", "金叉", priority=1, tier="P1"),
        _ev("000003.SZ", "30m", "金叉", priority=1, tier="P1"),
    ]
    text = format_notification(events, first_run=False)
    assert "死叉" in text and "60分钟金叉" in text and "30分钟金叉" in text


def test_annotate_events_adds_tier(tmp_path, monkeypatch):
    """annotate_events 给事件附加 held/priority/tier，一次读盘。"""
    from mystery.services import watchlist as w
    from mystery.services import minute_macd as mm
    f = tmp_path / "watchlist.json"
    monkeypatch.setattr(w, "_DEFAULT_WATCHLIST", str(f))
    w.save_watchlist(["600519.SH", "000001.SZ"])
    w.set_priority("000001.SZ", 2)
    events = [_ev("600519.SH", "30m", "金叉"), _ev("000001.SZ", "60m", "金叉")]
    # 不查 5w 均线
    mm.annotate_events(events, check_ma5w=False)
    by_code = {e["code"]: e for e in events}
    assert by_code["600519.SH"]["tier"] == "P9"
    assert by_code["000001.SZ"]["priority"] == 2
    assert by_code["000001.SZ"]["tier"] == "P2"

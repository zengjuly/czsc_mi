"""W161 单测：观测规则导出到 JSON + 回灌 + 改动即推送触发。

全部用临时库 / monkeypatch，零网络、零生产库、零真实 git 操作。
"""
from __future__ import annotations

import json

import pytest

from mystery.services import watch_sync
from mystery.store.db import MysteryDB


def _seed(db):
    rid = db.add_rule("600150.SH", "船舶", "AND", "周线金叉", True, True,
                      [{"metric": "macd", "period": "weekly", "op": "golden",
                        "n": 12, "note": "周线"}])
    db.add_rule("000400.SZ", "许继", "OR", "三条件", True, True,
                [{"metric": "ma", "period": "daily", "op": "below", "n": 20},
                 {"metric": "macd", "period": "30m", "op": "death", "n": 12}])
    return rid


def test_export_rules_shape(tmp_path):
    db = MysteryDB(str(tmp_path / "w161.db"))
    _seed(db)
    d = watch_sync.export_rules(db)
    assert d["kind"] == "czsc_mi_watch_rules"
    assert d["schema"] == 1 and d["count"] == 2
    r0 = d["rules"][0]
    # 只含定义字段，不含运行态
    assert set(r0) >= {"symbol", "name", "logic", "reason", "enabled", "notify", "conditions"}
    assert "id" not in r0 and "hit_count" not in r0 and "last_hit_date" not in r0
    c0 = r0["conditions"][0]
    assert set(c0) == {"metric", "period", "n", "op", "threshold", "note"}


def test_export_import_roundtrip(tmp_path):
    db1 = MysteryDB(str(tmp_path / "a.db"))
    _seed(db1)
    payload = watch_sync.export_rules(db1)

    db2 = MysteryDB(str(tmp_path / "b.db"))
    res = watch_sync.import_rules(db2, payload, mode="replace")
    assert res["added"] == 2 and res["removed"] == 0
    rules = db2.list_rules()
    assert len(rules) == 2
    by_sym = {r["symbol"]: r for r in rules}
    assert by_sym["600150.SH"]["name"] == "船舶"
    assert by_sym["600150.SH"]["logic"] == "AND"
    assert by_sym["600150.SH"]["conditions"][0]["metric"] == "macd"
    assert by_sym["000400.SZ"]["conditions"][0]["n"] == 20


def test_import_replace_removes_old(tmp_path):
    db = MysteryDB(str(tmp_path / "r.db"))
    _seed(db)
    db.add_rule("999999.SZ", "待清除", "AND", "", True, False, [])
    payload = {"kind": "czsc_mi_watch_rules", "schema": 1, "rules": [
        {"symbol": "000001.SZ", "name": "平安", "logic": "AND", "reason": "",
         "enabled": True, "notify": False,
         "conditions": [{"metric": "ma", "period": "daily", "op": "above", "n": 5}]}]}
    res = watch_sync.import_rules(db, payload, mode="replace")
    assert res["removed"] == 3 and res["added"] == 1
    assert [r["symbol"] for r in db.list_rules()] == ["000001.SZ"]


def test_write_rules_file_and_trigger(monkeypatch, tmp_path):
    db = MysteryDB(str(tmp_path / "w.db"))
    _seed(db)
    out = str(tmp_path / "rules.json")
    monkeypatch.setenv("MI_FAV_WATCH_RULES", out)

    calls = []
    monkeypatch.setattr("mystery.services.mifav_autosync.maybe_trigger",
                        lambda p, reason="", state_key="": calls.append((p, reason, state_key)) or True)

    triggered = watch_sync.sync_after_change(db, reason="watch_rule_added")
    assert triggered is True
    assert calls == [(out, "watch_rule_added", "watch_rules")]
    saved = json.loads(open(out, encoding="utf-8").read())
    assert saved["kind"] == "czsc_mi_watch_rules" and saved["count"] == 2


def test_sync_no_instance_still_writes_file(monkeypatch, tmp_path):
    """非部署环境（maybe_trigger 返回 False）仍应写出本地文件。"""
    db = MysteryDB(str(tmp_path / "n.db"))
    _seed(db)
    out = str(tmp_path / "local_rules.json")
    monkeypatch.setenv("MI_FAV_WATCH_RULES", out)
    monkeypatch.setenv("MI_FAV_INSTANCE", "")
    monkeypatch.setattr("mystery.services.mifav_autosync.maybe_trigger",
                        lambda p, reason="", state_key="": False)
    assert watch_sync.sync_after_change(db) is False
    assert json.loads(open(out, encoding="utf-8").read())["count"] == 2

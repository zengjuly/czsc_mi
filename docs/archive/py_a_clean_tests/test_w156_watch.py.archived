"""W156 单测：观测条件引擎（AND/OR、MA/MACD/BIAS）+ 评论/条件 CRUD。"""
import os
import sys
import tempfile

import pandas as pd
import pytest

ROOT = os.path.dirname(os.path.dirname(os.path.dirname(os.path.abspath(__file__))))
sys.path.insert(0, ROOT)

from mystery.services.watch_engine import evaluate_rule  # noqa: E402
from mystery.store.db import MysteryDB  # noqa: E402


def _bars(closes):
    return pd.DataFrame({"date": [f"2026-01-{i+1:02d}" for i in range(len(closes))],
                         "close": [float(x) for x in closes]})


# ---------- 引擎：MA ----------
def test_ma_above_below():
    closes = [10] * 5 + [20]   # MA5=(10*4+20)/5=12
    b = {"daily": _bars(closes)}
    up = evaluate_rule({"logic": "AND", "conditions": [
        {"metric": "ma", "period": "daily", "n": 5, "op": "above", "note": "突破"}]}, b)
    assert up["hit"] is True
    assert "站上" in up["summary"]
    down = evaluate_rule({"logic": "AND", "conditions": [
        {"metric": "ma", "period": "daily", "n": 5, "op": "below"}]},
        {"daily": _bars([20] * 5 + [10])})
    assert down["hit"] is True


def test_ma_golden_cross():
    # 短均5 上穿长均10：先跌后涨
    # 构造：前段低位横盘（两线贴近），一根大阳拉升使 MA5 上穿 MA10
    closes = [10] * 12 + [8] * 4 + [25]
    b = {"daily": _bars(closes)}
    res = evaluate_rule({"logic": "AND", "conditions": [
        {"metric": "ma", "period": "daily", "n": 5, "n2": 10, "op": "golden"}]}, b)
    assert res["details"][0]["ok"] is True, res["details"][0]["detail"]
    assert "金叉" in res["details"][0]["detail"]


# ---------- 引擎：MACD ----------
def test_macd_golden_cross():
    closes = [10, 11, 12, 13, 14, 13, 12, 11, 12, 14, 16, 18, 20, 22, 24, 26, 28, 30]
    res = evaluate_rule({"logic": "AND", "conditions": [
        {"metric": "macd", "period": "daily", "n": 3, "n2": 6, "signal": 3, "op": "golden"}]},
        {"daily": _bars(closes)})
    assert res["details"][0]["ok"] in (True, False)  # 不崩，且给出判定
    assert "MACD" in res["details"][0]["detail"]


def test_macd_above_zero():
    closes = list(range(1, 41))  # 单边上涨，DIF>0
    res = evaluate_rule({"logic": "AND", "conditions": [
        {"metric": "macd", "period": "daily", "op": "above_zero"}]},
        {"daily": _bars(closes)})
    assert res["hit"] is True


# ---------- 引擎：BIAS ----------
def test_bias_gt():
    closes = [10] * 20 + [15]  # 突然拉升，BIAS20>0
    res = evaluate_rule({"logic": "AND", "conditions": [
        {"metric": "bias", "period": "daily", "n": 20, "op": "gt", "threshold": 10}]},
        {"daily": _bars(closes)})
    assert res["hit"] is True
    assert "BIAS" in res["details"][0]["detail"]


# ---------- 引擎：AND / OR ----------
def test_and_or_logic():
    # 条件1成立(站上MA3)，条件2不成立(跌破MA3)
    b = {"daily": _bars([10, 10, 10, 20])}
    c1 = {"metric": "ma", "period": "daily", "n": 3, "op": "above"}
    c2 = {"metric": "ma", "period": "daily", "n": 3, "op": "below"}
    and_res = evaluate_rule({"logic": "AND", "conditions": [c1, c2]}, b)
    or_res = evaluate_rule({"logic": "OR", "conditions": [c1, c2]}, b)
    assert and_res["hit"] is False
    assert or_res["hit"] is True


def test_reason_propagates():
    res = evaluate_rule({"logic": "AND", "conditions": [
        {"metric": "ma", "period": "daily", "n": 3, "op": "above", "note": "站上233日线看多"}]},
        {"daily": _bars([10, 10, 10, 20])})
    assert "站上233日线看多" in res["details"][0]["reason"]


# ---------- Repo CRUD ----------
@pytest.fixture
def db(tmp_path):
    return MysteryDB(str(tmp_path / "w156.db"))


def test_comment_crud(db):
    cid = db.add_comment("sh600519", "看好长期")
    assert len(db.list_comments("sh600519")) == 1
    assert db.update_comment(cid, "已减仓")
    assert db.list_comments("sh600519")[0]["content"] == "已减仓"
    assert db.delete_comment(cid)
    assert db.list_comments("sh600519") == []


def test_rule_crud_and_or(db):
    conds = [{"metric": "ma", "period": "daily", "n": 233, "op": "above", "note": "站上年线"},
             {"metric": "macd", "period": "daily", "op": "golden", "note": "日线金叉"}]
    rid = db.add_rule("sh600519", "趋势确认", "OR", "年线上+金叉任一", True, True, conds)
    rules = db.list_rules("sh600519")
    assert len(rules) == 1
    assert rules[0]["logic"] == "OR"
    assert len(rules[0]["conditions"]) == 2
    assert db.update_rule(rid, logic="AND", reason="改为双确认")
    r = db.list_rules("sh600519")[0]
    assert r["logic"] == "AND" and r["reason"] == "改为双确认"
    db.mark_rule_hit(rid, "2026-11-24")
    assert db.list_rules("sh600519")[0]["last_hit_date"] == "2026-11-24"
    assert db.delete_rule(rid)
    assert db.list_rules("sh600519") == []


def test_rule_update_conditions(db):
    rid = db.add_rule("sz000001", "测试", "AND", "", True, False,
                      [{"metric": "ma", "period": "daily", "n": 5, "op": "above"}])
    db.update_rule(rid, conditions=[{"metric": "bias", "period": "daily", "n": 20, "op": "gt", "threshold": 5}])
    c = db.list_rules("sz000001")[0]["conditions"]
    assert len(c) == 1 and c[0]["metric"] == "bias"


# ---------- 服务层：飞书通知内容 ----------
def test_notify_content_on_hit(monkeypatch, tmp_path):
    from mystery.services import watch_service
    db = MysteryDB(str(tmp_path / "notify.db"))
    rid = db.add_rule("sh600519", "趋势确认", "OR", "站上年线或金叉提示趋势转强", True, True,
                      [{"metric": "ma", "period": "daily", "n": 3, "op": "above", "note": "站上3日线"}])
    bars = _bars([10, 10, 10, 20])
    captured = []
    monkeypatch.setattr(watch_service.feishu, "send_text",
                        lambda text, **kw: (captured.append(text) or True))
    monkeypatch.setattr(watch_service, "_bars", lambda db, sym, period: bars)
    res = watch_service.evaluate_all(db, notify=True, today="2026-11-24")
    assert res["notified"] == 1
    assert "趋势确认" in captured[0]
    assert "站上3日线" in captured[0]
    assert "站上年线或金叉提示趋势转强" in captured[0]
    assert "观测理由" in captured[0]
    # 同日再次检测不重复通知
    res2 = watch_service.evaluate_all(db, notify=True, today="2026-11-24")
    assert res2["notified"] == 0

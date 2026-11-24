"""mystery.services.watch_service — 定制观测的编排服务（W156）。

职责：
1. list_rules_with_status(db) —— 后台表格数据源：规则 + 最新命中状态/理由。
2. evaluate_all(db, symbols=None, notify=True) —— 后台分析任务调用：
   遍历启用规则 → 取对应 period K 线 → evaluate_rule → 汇总表格行；
   命中且（今日未通知过或首次）时经 feishu.send_text 通知（含条件与理由）。
3. 通知去重：用 watch_rule.last_hit_date 记录最近命中日；同一自然日首次命中才发，
   避免每次扫描刷屏。规则 reason（观测理由）随通知一起发出。

DB 依赖只在此模块，engine 保持纯函数。
"""
from __future__ import annotations

from datetime import date
import logging
from typing import Any, Dict, List, Optional

from . import feishu
from .watch_engine import evaluate_rule

logger = logging.getLogger(__name__)

_VALID_PERIODS = ("daily", "weekly", "30m", "60m")


def _bars(db, symbol: str, period: str):
    if period not in _VALID_PERIODS:
        return None
    try:
        return db.load_kline(symbol, period=period)
    except Exception as e:
        logger.warning(f"[watch] 取K线失败 {symbol}/{period}: {str(e)[:80]}")
        return None


def evaluate_all(db, symbols: Optional[List[str]] = None,
                 notify: bool = True, *, today: Optional[str] = None) -> Dict[str, Any]:
    """评估全部启用规则，返回 {rows, notified}。

    rows: 汇总表格行（dict），字段：symbol/name/logic/条件摘要/状态/观测理由/最近命中。
    notified: 本次发出的飞书通知条数。
    """
    today = today or date.today().isoformat()
    rules = db.list_rules(enabled_only=True)
    if symbols:
        symset = set(symbols)
        rules = [r for r in rules if r.get("symbol") in symset]
    rows: List[Dict[str, Any]] = []
    notified = 0
    for rule in rules:
        bp = {}
        for c in rule.get("conditions") or []:
            p = str(c.get("period", "daily"))
            if p not in bp:
                bp[p] = _bars(db, rule["symbol"], p)
        res = evaluate_rule(rule, bp)
        hit = bool(res["hit"])
        rows.append({
            "id": rule["id"],
            "symbol": rule["symbol"],
            "name": rule["name"],
            "logic": rule["logic"],
            "hit": hit,
            "status": "✅ 成立" if hit else "— 未成立",
            "条件": res["summary"],
            "观测理由": rule.get("reason", ""),
            "最近命中": rule.get("last_hit_date", "") or "—",
        })
        if hit:
            # 首次命中或跨日命中：更新 last_hit_date/hit_count
            first_of_day = (rule.get("last_hit_date") or "") != today
            db.mark_rule_hit(rule["id"], today)
            if notify and rule.get("notify") and first_of_day:
                text = (f"📌 观测条件成立｜{rule['symbol']} {rule['name']}\n"
                        f"条件（{res['logic']}）：{res['summary']}\n"
                        f"观测理由：{rule.get('reason') or '（未填写）'}")
                if feishu.send_text(text, prefix="观测提醒 "):
                    notified += 1
                else:
                    logger.warning(f"[watch] 飞书通知发送失败 rule={rule['id']}")
    return {"rows": rows, "notified": notified}


def list_rules_with_status(db) -> List[Dict[str, Any]]:
    """后台表格：列出全部规则（含停用）+ 当前状态（不重算指标，展示最近命中）。"""
    out = []
    for r in db.list_rules():
        cond_summary = "; ".join(
            f"{c['metric']}/{c['period']}/{c['op']}" + (f"(n={c['n']})" if c.get("n") else "")
            for c in r.get("conditions") or [])
        out.append({
            "id": r["id"],
            "symbol": r["symbol"],
            "name": r["name"],
            "logic": r["logic"],
            "enabled": "启用" if r.get("enabled") else "停用",
            "notify": "开" if r.get("notify") else "关",
            "条件": cond_summary,
            "观测理由": r.get("reason", ""),
            "最近命中": r.get("last_hit_date") or "—",
            "命中次数": r.get("hit_count", 0),
        })
    return out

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

import pandas as pd

from ..adapters import codes as _codes
from . import feishu
from .watch_engine import evaluate_rule

logger = logging.getLogger(__name__)

_VALID_PERIODS = ("daily", "weekly", "30m", "60m")


def _minute_df(db, symbol: str, period: str):
    """W160：从分钟K线表 stock_kline_min30 读取 30m/60m，返回英文列 DataFrame。

    分钟K线与日线不同库表：code 用内部格式（600150.SH）、列名为 dt，
    而 db.load_kline 只查 stock_kline_data（code 为 sh.600150、列名为 date）。
    直接用当前 db 的连接读，既不引入 Min30Repo 建表副作用，也保证多实例库一致。
    """
    conn = db._connect()
    try:
        rows = conn.execute(
            "SELECT dt, close FROM stock_kline_min30 "
            "WHERE code=? AND period=? ORDER BY dt", (symbol, period)).fetchall()
    finally:
        conn.close()
    if not rows:
        return None
    return pd.DataFrame({"date": [r[0] for r in rows],
                         "close": [r[1] for r in rows]})


def _weekly_from_daily(daily):
    """W160：weekly 表缺该票时，由日 K 按自然周重采样出 MA5周样本。"""
    if daily is None or len(daily) == 0 or "date" not in daily.columns:
        return None
    try:
        d = daily.copy()
        d["date"] = pd.to_datetime(d["date"])
        d = d.set_index("date").sort_index()
        w = d["close"].resample("W-FRI").last().dropna()
        return pd.DataFrame({"date": [x.strftime("%Y-%m-%d") for x in w.index],
                             "close": w.tolist()})
    except Exception as e:  # noqa: BLE001
        logger.warning(f"[watch] 周线重采样失败: {str(e)[:80]}")
        return None


def _bars(db, symbol: str, period: str):
    """W160：按周期正确取数（修正原实现直接用原始 symbol 查库导致恒空）。

    - daily/weekly：stock_kline_data 的 code 为 ``sh.600150``（db_code_of 格式），
      原始规则 symbol 为 ``600150.SH`` / ``sh600150``，必须归一化再查。
    - 30m/60m：数据在 stock_kline_min30 表，需走 Min30Repo（内部 code 格式）。
    - weekly 缺该票时由 daily 重采样兜底，避免"无K线"误报。
    """
    if period not in _VALID_PERIODS:
        return None
    try:
        internal = _codes.normalize_symbol(symbol)  # 600150.SH / sh600150 → 600150.SH
        if period in ("30m", "60m"):
            return _minute_df(db, internal, period)
        db_code = _codes.db_code_of(symbol)  # → sh.600150
        df = db.load_kline(db_code, period=period)
        if period == "weekly" and (df is None or len(df) == 0):
            # 日线重采样兜底：部分票无独立 weekly 表记录
            daily = db.load_kline(db_code, period="daily")
            df = _weekly_from_daily(daily)
        return df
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

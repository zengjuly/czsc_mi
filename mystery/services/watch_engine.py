"""mystery.services.watch_engine — 定制观测条件检测引擎（W156）。

支持的指标（metric）：
  ma   均线：op=above(站上)/below(跌破)/golden(短均上穿长均)/death(短均下穿长均)
            n=均线周期（如 233）；golden/death 时 n=短周期、n2=长周期（用 n 与 threshold? 不用，见下）
  macd MACD：op=golden(金叉)/death(死叉)/above_zero(DIF>0)/below_zero(DIF<0)
            n=fast(默认12)、n2=slow(默认26)、signal 默认9 —— 用 fast/slow/signal 字段
  bias 乖离率：op=gt(大于)/lt(小于)，threshold=阈值(%)，n=均线周期

为保持条件结构统一，约定：
  n        : 均线周期 / MACD fast
  n2       : MACD slow（仅 macd 用；golden/death 的 MA 长短用 n + n2）
  signal   : MACD signal（仅 macd 用）
  threshold: BIAS 阈值百分比 / MA 穿越的第二条均线周期

条件结构（dict）：
  {metric, period, n, n2, signal, op, threshold, note}
period: daily | weekly | 30m | 60m（从 DB 读对应 period 的 K 线；weekly 表若无则跳过）

与或（rule.logic）：AND = 全部子条件成立；OR = 任一子条件成立。

对外主函数：evaluate_rule(rule, bars_by_period) -> dict
  bars_by_period: {period: DataFrame(英文列 date/close/...)}，由调用方（隔离 DB 依赖）注入，
  便于纯函数单测。
"""
from __future__ import annotations

from typing import Any, Dict, List, Optional

from ..core.macd import macd as macd_calc


def _closes(bars) -> List[float]:
    if bars is None or len(bars) == 0:
        return []
    try:
        return [float(x) for x in bars["close"].tolist() if x is not None]
    except Exception:
        return []


def _ma_series(closes: List[float], n: int) -> Optional[List[float]]:
    if n <= 0 or len(closes) < n:
        return None
    return [sum(closes[i - n + 1:i + 1]) / n for i in range(n - 1, len(closes))]


def _eval_one(cond: Dict, bars) -> Dict[str, Any]:
    """计算单个条件，返回 {ok, reason, detail}。"""
    closes = _closes(bars)
    metric = str(cond.get("metric", "ma")).lower()
    op = str(cond.get("op", "above")).lower()
    n = int(cond.get("n", 0) or 0)
    note = str(cond.get("note", "") or "")
    base = {"metric": metric, "op": op, "note": note, "ok": False, "reason": "", "detail": ""}

    if not closes:
        base["reason"] = "无K线数据"
        return base

    if metric == "ma":
        # 站上/跌破：close vs MA(n)
        if op in ("above", "below"):
            ma = _ma_series(closes, n)
            if not ma:
                base["reason"] = f"样本不足（需{n}根，实际{len(closes)}根）"
                return base
            cur, m = closes[-1], ma[-1]
            prev = ma[-2] if len(ma) >= 2 else m
            ok = (cur > m) if op == "above" else (cur < m)
            word = "站上" if op == "above" else "跌破"
            base["ok"] = ok
            base["detail"] = f"收盘{cur:.2f} {word} MA{n}={m:.2f}"
            base["reason"] = (f"{note}。" if note else "") + base["detail"]
            return base
        # 金叉/死叉：短均 n 上/下穿长均 n2（n2 缺省用 threshold 或 233）
        if op in ("golden", "death"):
            n2 = int(cond.get("n2", 0) or 0) or int(cond.get("threshold", 0) or 0) or 233
            short, long = _ma_series(closes, n), _ma_series(closes, n2)
            if not short or not long:
                base["reason"] = f"样本不足（需{max(n,n2)}根，实际{len(closes)}根）"
                return base
            # 对齐尾部：short 从 n-1 起、long 从 n2-1 起，取共同尾部
            k = min(len(short), len(long))
            s, l = short[-k:], long[-k:]
            if k < 2:
                base["reason"] = "交叉判定需至少2根对齐样本"
                return base
            cross_up = s[-2] <= l[-2] and s[-1] > l[-1]
            cross_dn = s[-2] >= l[-2] and s[-1] < l[-1]
            ok = cross_up if op == "golden" else cross_dn
            word = "金叉" if op == "golden" else "死叉"
            base["ok"] = ok
            base["detail"] = f"MA{n}/MA{n2} 最新{word if ok else '未'+word}（{s[-1]:.2f}/{l[-1]:.2f}）"
            base["reason"] = (f"{note}。" if note else "") + base["detail"]
            return base

    if metric == "macd":
        fast = int(cond.get("n", 0) or 0) or 12
        slow = int(cond.get("n2", 0) or 0) or 26
        signal = int(cond.get("signal", 0) or 0) or 9
        res = macd_calc(closes, fast=fast, slow=slow, signal=signal)
        dif, dea = res.get("dif"), res.get("dea")
        if dif is None:
            base["reason"] = f"样本不足（实际{len(closes)}根）"
            return base
        if op in ("golden", "death"):
            cross = res.get("cross")
            ok = cross == ("golden" if op == "golden" else "death")
            word = "金叉" if op == "golden" else "死叉"
            base["ok"] = ok
            base["detail"] = f"MACD({fast},{slow},{signal}) 最新{word if ok else '未'+word}（DIF={dif} DEA={dea}）"
        elif op in ("above_zero", "below_zero"):
            ok = (dif > 0) if op == "above_zero" else (dif < 0)
            word = "零轴上" if op == "above_zero" else "零轴下"
            base["ok"] = ok
            base["detail"] = f"DIF={dif} {word}（DEA={dea}）"
        else:
            base["reason"] = f"未知MACD操作 {op}"
            return base
        base["reason"] = (f"{note}。" if note else "") + base["detail"]
        return base

    if metric == "bias":
        n = n or 20
        ma = _ma_series(closes, n)
        if not ma or ma[-1] <= 0:
            base["reason"] = f"样本不足或均线为0（需{n}根）"
            return base
        bias = (closes[-1] / ma[-1] - 1) * 100
        thr = float(cond.get("threshold", 0) or 0)
        ok = (bias > thr) if op == "gt" else (bias < thr)
        word = ">" if op == "gt" else "<"
        base["ok"] = ok
        base["detail"] = f"BIAS{n}={bias:.2f}% {word} 阈值{thr}%"
        base["reason"] = (f"{note}。" if note else "") + base["detail"]
        return base

    base["reason"] = f"未知指标 {metric}"
    return base


def evaluate_rule(rule: Dict, bars_by_period: Dict[str, Any]) -> Dict[str, Any]:
    """评估一个观测规则（组）：逐条件计算 + AND/OR 组合。

    rule: {id, symbol, name, logic, reason, conditions:[cond,...]}
    bars_by_period: {period: DataFrame}
    returns: {rule_id, symbol, name, logic, hit, details:[{cond,ok,reason}], summary}
    """
    logic = str(rule.get("logic", "AND")).upper()
    conds = rule.get("conditions") or []
    results = []
    for c in conds:
        period = str(c.get("period", "daily"))
        r = _eval_one(c, bars_by_period.get(period))
        results.append({"cond": c, **r})
    if not results:
        hit = False
    elif logic == "OR":
        hit = any(r["ok"] for r in results)
    else:
        hit = all(r["ok"] for r in results)
    summary_parts = []
    for r in results:
        part = f"{'✓' if r['ok'] else '✗'} {r['detail'] or r['reason']}"
        note = str((r.get("cond") or {}).get("note", "") or "")
        if note:
            part = f"{part}（{note}）"
        summary_parts.append(part)
    return {
        "rule_id": rule.get("id"),
        "symbol": rule.get("symbol", ""),
        "name": rule.get("name", ""),
        "logic": logic,
        "hit": hit,
        "details": results,
        "summary": (f"[{logic}] " + (" 且 " if logic == "AND" else " 或 ").join(summary_parts)),
        "reason": rule.get("reason", ""),
    }

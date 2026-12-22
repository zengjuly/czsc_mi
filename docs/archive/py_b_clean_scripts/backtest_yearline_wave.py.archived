#!/usr/bin/env python3
"""250 日线主升浪战法 · 历史回测（事件驱动，只读本地日 K）。

在每只票的历史序列上定位 MA5 上穿 MA250 的「穿」信号，按战法条件评估，
模拟买入后按**用户确认口径**止损（收盘破年线≥3% 或 连续3日收盘低于年线），
统计胜率 / 平均收益 / 盈亏比 / 止损触发率 / 最大回撤，供阈值校准。

两种入场模式对比：
- cross：穿信号当日收盘买入（早、信号多、假突破多）
- pullback：穿后回踩年线守住再买（晚、信号少、确认强）

用法：
  python scripts/backtest_yearline_wave.py --db <mystery_cache.db> [--limit 300]
      [--hold 60] [--params-json p.json] [--symbol 600150.SH]
      [--out /workspace/backtest.json]
仅用标准库 + mystery.core.yearline_wave，不联网、不写业务库。
"""
from __future__ import annotations

import argparse
import bisect
import json
import os
import sqlite3
import statistics
import sys
from pathlib import Path
from typing import Any, Dict, List, Optional, Tuple

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
from mystery.core import yearline_wave as yw  # noqa: E402


def load_bars(db_path: str, codes: Optional[List[str]] = None,
              limit: Optional[int] = None) -> Dict[str, List[Dict]]:
    """从本地 SQLite 读日 K（前复权口径），按 code 分组、日期升序。"""
    con = sqlite3.connect(f"file:{db_path}?mode=ro", uri=True)
    con.row_factory = sqlite3.Row
    try:
        where, args = "period='daily'", []
        if codes:
            qs = ",".join("?" for _ in codes)
            where += f" AND code IN ({qs})"
            args += list(codes)
        sql = (f"SELECT code,date,open,high,low,close,volume,amount,pctChg "
               f"FROM stock_kline_data WHERE {where} ORDER BY code,date")
        cur = con.execute(sql, args)
        out: Dict[str, List[Dict]] = {}
        for r in cur:
            c = r["code"]
            if limit and c not in out and len(out) >= limit:
                break
            out.setdefault(c, []).append({
                "dt": str(r["date"])[:10],
                "open": r["open"], "high": r["high"],
                "low": r["low"], "close": r["close"],
                "volume": r["volume"] or 0.0, "amount": r["amount"] or 0.0,
            })
        return out
    finally:
        con.close()


def cross_events(ma: Dict[int, List[Optional[float]]], cm: int) -> List[int]:
    """定位 MA5 上穿 MA{cm} 的所有索引（事件驱动，避免逐日全量 evaluate）。"""
    m5, ml = ma.get(5) or [], ma.get(cm) or []
    ev = []
    for i in range(1, min(len(m5), len(ml))):
        if None in (m5[i], m5[i - 1], ml[i], ml[i - 1]):
            continue
        if m5[i - 1] <= ml[i - 1] and m5[i] > ml[i]:
            ev.append(i)
    return ev


def simulate_trade(rows: List[Dict], ma: Dict[int, List[Optional[float]]],
                   sig: int, entry_mode: str, hold: int,
                   p: Dict, ctx: Dict) -> Optional[Dict[str, Any]]:
    """自 sig 起模拟一笔交易：入场 → 逐日止损检查 → 到期/触发退出。"""
    n = len(rows)
    entry_i = sig
    if entry_mode == "pullback":
        # 回踩确认入场：sig 后 PULLBACK_DAYS 内，首次收盘≥MA250×0.98、
        # 且当日/前一日曾触及 MA250×1.02 的那天收盘买入
        days = int(yw._p(p, "PULLBACK_DAYS", 10))
        touch = float(yw._p(p, "PULLBACK_TOUCH", 1.02))
        holdc = float(yw._p(p, "PULLBACK_HOLD", 0.98))
        m250 = ma.get(250) or []
        entry_i = None
        for j in range(sig + 1, min(n - 1, sig + days) + 1):
            if j >= len(m250) or m250[j] is None:
                continue
            touched = any(rows[k]["low"] <= m250[k] * touch
                          for k in range(sig + 1, j + 1)
                          if k < len(m250) and m250[k] is not None)
            if touched and rows[j]["close"] >= m250[j] * holdc:
                entry_i = j
                break
        if entry_i is None:
            return None
    if entry_i >= n - 1:
        return None
    entry = rows[entry_i]["close"]
    if entry <= 0:
        return None
    max_hold = min(hold, n - 1 - entry_i)
    exit_i, exit_reason = entry_i + max_hold, "持有到期"
    mae = 0.0  # 最大不利变动
    for j in range(entry_i + 1, entry_i + max_hold + 1):
        st = yw.check_stop(rows, ma, j, p)
        dd = (rows[j]["close"] - entry) / entry
        mae = min(mae, dd)
        if st["triggered"]:
            exit_i, exit_reason = j, st["reason"]
            break
    exit_p = rows[exit_i]["close"]
    ret = exit_p / entry - 1.0
    # 期间最高收益（用于盈亏比参考）
    mfe = max((rows[j]["close"] / entry - 1.0)
              for j in range(entry_i + 1, exit_i + 1)) if exit_i > entry_i else 0.0
    return {
        "symbol": ctx.get("symbol", ""), "signal_date": rows[sig]["dt"],
        "entry_date": rows[entry_i]["dt"], "exit_date": rows[exit_i]["dt"],
        "entry": round(entry, 3), "exit": round(exit_p, 3),
        "ret": round(ret * 100, 2), "hold_days": exit_i - entry_i,
        "exit_reason": exit_reason, "mae": round(mae * 100, 2),
        "mfe": round(mfe * 100, 2),
    }


def load_index_env(db_path: str, index_code: str) -> Optional[Dict[str, Any]]:
    """大盘环境过滤：指数的 close > MA250 视为牛市。缺数据返回 None（不过滤）。"""
    try:
        con = sqlite3.connect(f"file:{db_path}?mode=ro", uri=True)
        con.row_factory = sqlite3.Row
        rows = con.execute(
            "select date,close from stock_kline_data "
            "where code=? and period='daily' order by date", (index_code,)).fetchall()
        con.close()
        if len(rows) < 250:
            return None
        dates = [str(r["date"])[:10] for r in rows]
        closes = [float(r["close"]) for r in rows]
        ma250 = yw._ma_series(closes, 250)
        return {"dates": dates, "closes": closes, "ma250": ma250}
    except Exception:
        return None


def _is_bull(env: Optional[Dict[str, Any]], date: str) -> Optional[bool]:
    if not env:
        return None
    j = bisect.bisect_right(env["dates"], date) - 1
    if j < 0 or env["ma250"][j] is None:
        return None
    return env["closes"][j] > env["ma250"][j]


def run(data: Dict[str, List[Dict]], params: Dict, hold: int,
        modes: Tuple[str, ...], min_gap: int,
        index_env: Optional[Dict[str, Any]] = None,
        env_mode: str = "off") -> Dict[str, Any]:
    p = params
    cm = int(yw._p(p, "CROSS_MA", 250))
    lookback = int(yw._p(p, "LOOKBACK", 750))
    report: Dict[str, Any] = {
        "params": {k: p.get(k, yw.DEFAULTS[k]) for k in yw.DEFAULTS},
        "hold_days": hold, "codes": len(data), "modes": {},
        "env_mode": env_mode, "env_note": "",
    }
    if env_mode != "off" and not index_env:
        report["env_note"] = "指定环境过滤但指数数据不足，已自动关闭"
    for mode in modes:
        trades: List[Dict] = []
        n_signal = n_candidate = 0
        for code, bars in data.items():
            if len(bars) < lookback + 30:
                continue
            rows = yw._normalize_bars(bars)
            closes = [r["close"] for r in rows]
            vols = [r["volume"] for r in rows]
            amts = [r.get("amount") or 0.0 for r in rows]
            need = {5, 10, 20, 25, 30, 60, 250, cm,
                    int(yw._p(p, "CROSS_MA_AUX", 25))}
            ma = {n: yw._ma_series(closes, n) for n in need}
            ma["_vol5"] = yw._ma_series(vols, 5)
            ma["_vol20"] = yw._ma_series(vols, int(yw._p(p, "VOL_MA_N", 20)))
            ma["_amt20"] = yw._ma_series(amts, 20)
            evs = cross_events(ma, cm)
            last_sig = -10 ** 6
            for sig in evs:
                if sig < lookback or sig - last_sig < min_gap or sig >= len(rows) - 2:
                    continue
                last_sig = sig
                n_signal += 1
                # 信号日战法评估：是否候选（穿即买模式要求当日 verdict=候选）
                sub = rows[max(0, sig - lookback + 1): sig + 1]
                subcloses = [r["close"] for r in sub]
                subma = {n: yw._ma_series(subcloses, n) for n in need}
                subvols = [r["volume"] for r in sub]
                subamts = [r.get("amount") or 0.0 for r in sub]
                subma["_vol5"] = yw._ma_series(subvols, 5)
                subma["_vol20"] = yw._ma_series(subvols, int(yw._p(p, "VOL_MA_N", 20)))
                subma["_amt20"] = yw._ma_series(subamts, 20)
                flat = yw.assess_flat(sub, subma, len(sub) - 1, p)
                clu = yw.assess_cluster(sub, subma, len(sub) - 1, p)
                turn = yw.assess_turn(subma, len(sub) - 1, p)
                cross = yw.detect_cross(subma, len(sub) - 1, p)
                filt = yw.check_filters(sub, subma, len(sub) - 1, p, {"symbol": code})
                if not (flat.get("flat") and clu.get("ok") and turn.get("ok")
                        and cross.get("cross") and filt.get("ok")):
                    continue
                # 大盘环境过滤（env_only: 仅牛市信号；env_split: 分组统计不筛）
                bull = _is_bull(index_env, rows[sig]["dt"])
                if env_mode == "env_only" and bull is False:
                    continue
                n_candidate += 1
                tr = simulate_trade(rows, ma, sig, mode, hold, p, {"symbol": code})
                if tr:
                    tr["env"] = "牛市" if bull is True else ("熊市" if bull is False else "未知")
                    trades.append(tr)
        rets = [t["ret"] for t in trades]
        wins = [r for r in rets if r > 0]
        losses = [r for r in rets if r <= 0]
        stops = [t for t in trades if "有效跌破" in t["exit_reason"]]
        summary = {
            "signals": n_signal, "candidates": n_candidate, "trades": len(trades),
            "win_rate": round(len(wins) / len(rets) * 100, 2) if rets else None,
            "avg_ret": round(statistics.mean(rets), 2) if rets else None,
            "median_ret": round(statistics.median(rets), 2) if rets else None,
            "avg_win": round(statistics.mean(wins), 2) if wins else None,
            "avg_loss": round(statistics.mean(losses), 2) if losses else None,
            "profit_factor": round(sum(wins) / abs(sum(losses)), 3)
            if losses and sum(losses) != 0 else None,
            "stop_rate": round(len(stops) / len(trades) * 100, 2) if trades else None,
            "avg_mae": round(statistics.mean(t["mae"] for t in trades), 2) if trades else None,
            "avg_hold": round(statistics.mean(t["hold_days"] for t in trades), 1) if trades else None,
            "best": max(rets) if rets else None, "worst": min(rets) if rets else None,
        }
        # 大盘环境分组（验证战法"顺大势"逻辑）
        by_env: Dict[str, List[float]] = {}
        for t in trades:
            by_env.setdefault(t.get("env", "未知"), []).append(t["ret"])
        env_summary = {}
        for k, rs in by_env.items():
            env_summary[k] = {
                "n": len(rs),
                "win_rate": round(sum(1 for r in rs if r > 0) / len(rs) * 100, 2),
                "avg_ret": round(statistics.mean(rs), 2),
                "median_ret": round(statistics.median(rs), 2),
            }
        report["modes"][mode] = {"summary": summary, "env_summary": env_summary,
                                 "trades": trades[:200]}
    return report


def main() -> None:
    ap = argparse.ArgumentParser()
    ap.add_argument("--db", required=True)
    ap.add_argument("--limit", type=int, default=0)
    ap.add_argument("--symbol", default="")
    ap.add_argument("--hold", type=int, default=60)
    ap.add_argument("--modes", default="cross,pullback")
    ap.add_argument("--min-gap", type=int, default=60, help="同票两次信号最小间隔")
    ap.add_argument("--params-json", default="")
    ap.add_argument("--index-code", default="sh.000001", help="大盘环境指数代码")
    ap.add_argument("--env-mode", default="env_split",
                    choices=["off", "env_only", "env_split"],
                    help="off=不过滤 / env_only=仅牛市信号 / env_split=分组统计")
    ap.add_argument("--out", default="")
    a = ap.parse_args()

    params = dict(yw.DEFAULTS)
    if a.params_json and Path(a.params_json).exists():
        params.update(json.loads(Path(a.params_json).read_text(encoding="utf-8")))
    codes = [a.symbol] if a.symbol else None
    data = load_bars(a.db, codes, a.limit or None)
    print(f"[backtest] 读取 {len(data)} 只票日K", file=sys.stderr)
    env = load_index_env(a.db, a.index_code) if a.env_mode != "off" else None
    rep = run(data, params, a.hold, tuple(x.strip() for x in a.modes.split(",") if x.strip()),
              a.min_gap, index_env=env, env_mode=a.env_mode)
    txt = json.dumps(rep, ensure_ascii=False, indent=2)
    if a.out:
        Path(a.out).parent.mkdir(parents=True, exist_ok=True)
        Path(a.out).write_text(txt, encoding="utf-8")
        print(f"[backtest] 写入 {a.out}", file=sys.stderr)
    for mode, blk in rep["modes"].items():
        s = blk["summary"]
        print(f"\n=== 模式 {mode} ===")
        print(f"信号 {s['signals']} / 候选 {s['candidates']} / 成交 {s['trades']}")
        print(f"胜率 {s['win_rate']}% | 平均 {s['avg_ret']}% | 中位 {s['median_ret']}%")
        print(f"盈亏比 {s['profit_factor']} | 止损率 {s['stop_rate']}% | "
              f"平均MAE {s['avg_mae']}% | 平均持有 {s['avg_hold']}日")
        print(f"最好 {s['best']}% | 最差 {s['worst']}%")
        env_sum = blk.get("env_summary") or {}
        if env_sum:
            parts = [f"{k}: n={v['n']} 胜率{v['win_rate']}% 均{v['avg_ret']}%"
                     for k, v in sorted(env_sum.items())]
            print("环境分组 | " + " | ".join(parts))


if __name__ == "__main__":
    main()

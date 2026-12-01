"""生成 wave3 三浪主升金标（W245）。

数据源：w241_gold.json 真实日K（3 股 × 1200 根）+ pandas 重采样周K/月K（复刻生产 resample）。
覆盖：
- 真实股票 evaluate（日/周/月三周期，位置/结构/铁律/流程/仓位全字段）；
- 合成用例：第一浪确认/二浪不合格/第三浪放量突破/数据不足/无结构；
- 组合层：evaluate_portfolio + correlation_matrix + portfolio_risk（含高相关缩放）；
- 纯函数单元：iron_rules/workflow/position_size/pearson 边界。

输出 fixture 到 mystery-core/tests/fixtures/wave3_gold.json。
"""
import json
import math
import sys
from pathlib import Path

import pandas as pd

ROOT = Path(__file__).resolve().parent.parent
sys.path.insert(0, str(ROOT))

from mystery.core import wave3

SRC = ROOT / "rust/crates/mystery-core/tests/fixtures/w241_gold.json"
OUT = ROOT / "rust/crates/mystery-core/tests/fixtures/wave3_gold.json"

_AGG = {'open': 'first', 'high': 'max', 'low': 'min', 'close': 'last', 'volume': 'sum'}
_RULE = {'1w': 'W-FRI', '1M': 'ME'}


def to_records(rows):
    """w241 日K dict → wave3 可消费的 record（带 dt 字段）。"""
    return [{"dt": str(r["date"])[:10], "open": float(r["open"]),
             "high": float(r["high"]), "low": float(r["low"]),
             "close": float(r["close"]), "volume": float(r["volume"])}
            for r in rows]


def resample_records(rows, freq):
    """复刻 market.resample：W-FRI / ME，含最少根数过滤 + 保留最新周期。"""
    df = pd.DataFrame(rows)
    df['date'] = pd.to_datetime(df['date'])
    df = df.sort_values('date').drop_duplicates(subset=['date'], keep='last')
    df = df[df['date'].dt.dayofweek < 5]
    counts = df.set_index('date').resample(_RULE[freq]).size()
    r = df.set_index('date').resample(_RULE[freq]).agg(_AGG)
    r = r.dropna(subset=['close'])
    min_bars = 3 if freq == '1w' else 10
    keep = counts >= min_bars
    keep = keep.reindex(r.index, fill_value=False)
    if len(keep) > 0:
        keep.iloc[-1] = True
    r = r[keep].reset_index()
    r['date'] = r['date'].dt.strftime('%Y-%m-%d')
    return to_records(r.to_dict('records'))


def main():
    src = json.loads(SRC.read_text())
    fixture = {"cases": {}, "synthetic": {}, "portfolio": {}}

    EQUITY, RISK = 1_000_000.0, 0.01
    for sym, rows in src["bars"].items():
        daily = to_records(rows)
        weekly = resample_records(rows, '1w')
        monthly = resample_records(rows, '1M')
        a = wave3.evaluate(daily, weekly, monthly, equity=EQUITY,
                           risk_pct=RISK, symbol=sym, name=sym[:6])
        fixture["cases"][sym] = {
            "daily": daily, "weekly": weekly, "monthly": monthly,
            "expect": a,
        }
        w = a["wave"]
        print(f"{sym}: verdict={a['verdict']} phase={w['phase']} "
              f"stage={a['workflow']['stage']} hard={a['rules']['hard_pass']}/"
              f"{a['rules']['hard_total']} zone={a['positions']['位置摘要']} "
              f"w(周)={len(weekly)} w(月)={len(monthly)}")

    # ---- 合成用例：覆盖 detect_wave_structure 各分支 ----
    fixture["synthetic"] = build_synthetic()

    # ---- 组合层 ----
    fixture["portfolio"] = build_portfolio(src, EQUITY, RISK)

    OUT.write_text(json.dumps(fixture, ensure_ascii=False, indent=1, allow_nan=False))
    print(f"写入 {OUT} ({OUT.stat().st_size} bytes)")


def mk(o, h, l, c, v, dt):
    return {"dt": dt, "open": float(o), "high": float(h), "low": float(l),
            "close": float(c), "volume": float(v)}


def ramp(n, base=10.0, amp=0.3, vol=1000.0, dt0="2026-01-01"):
    """横盘震荡背景序列（按自然日递增日期），用于铺垫 MIN_BARS 根数。"""
    from datetime import date, timedelta
    d0 = date.fromisoformat(dt0)
    out = []
    for i in range(n):
        c = base + amp * ((i % 5) - 2)
        d = (d0 + timedelta(days=i)).isoformat()
        out.append(mk(c - 0.10, c + 0.20, c - 0.20, c, vol + i, d))
    return out


def make_breakout_sequence(base=10.0, dt0="2026-01-01"):
    """构造完整三浪：横盘60 + W1涨到19.5 + W2缩量回撤到14.6 + W3放量突破。"""
    from datetime import date, timedelta
    d0 = date.fromisoformat(dt0)
    bars = ramp(60, base=base, amp=0.3, vol=1000.0, dt0=dt0)

    def push(seq, o, h, l, c, v, day_offset):
        d = (d0 + timedelta(days=day_offset)).isoformat()
        seq.append(mk(o, h, l, c, v, d))

    k = 60
    push(bars, 15.0, 15.5, 14.9, 15.4, 1200, k); k += 1
    push(bars, 15.4, 16.5, 15.3, 16.4, 1400, k); k += 1
    push(bars, 16.4, 17.5, 16.3, 17.4, 1600, k); k += 1
    push(bars, 17.4, 18.5, 17.3, 18.4, 1800, k); k += 1
    push(bars, 18.4, 19.5, 18.3, 19.4, 2000, k); k += 1
    push(bars, 19.4, 19.4, 17.0, 17.1, 700, k); k += 1
    push(bars, 17.1, 17.1, 15.8, 15.9, 650, k); k += 1
    push(bars, 15.9, 15.9, 14.8, 14.9, 600, k); k += 1
    push(bars, 14.9, 15.0, 14.5, 14.6, 550, k); k += 1
    push(bars, 14.6, 16.0, 14.6, 15.8, 500, k); k += 1
    push(bars, 15.8, 18.0, 15.7, 17.9, 1500, k); k += 1
    push(bars, 17.9, 19.8, 17.8, 19.7, 2600, k); k += 1
    push(bars, 19.7, 20.6, 19.6, 20.5, 3000, k); k += 1
    return bars


def build_synthetic():
    out = {}

    def ev(daily, weekly=None, monthly=None, **kw):
        return wave3.evaluate(daily, weekly, monthly,
                              equity=kw.pop("equity", 1_000_000.0),
                              risk_pct=kw.pop("risk_pct", 0.01), **kw)

    # 1) 数据不足（<60 根有效日K）
    short = ramp(30)
    out["data_insufficient"] = {"daily": short, "expect": ev(short)}

    # 2) 完整三浪放量突破 → 候选（用同一份日K作周/月K使位置评估多头确认）
    bars = make_breakout_sequence()
    out["wave3_breakout"] = {"daily": bars, "weekly": bars, "monthly": bars,
                             "expect": ev(bars, bars, bars)}

    # 3) 无第一浪结构：窄幅震荡
    flat = [mk(10.0, 10.1, 9.9, 10.0 + 0.01 * (i % 3), 1000,
               f"2026-03-{i+1:02d}") for i in range(120)]
    out["no_wave1"] = {"daily": flat, "expect": ev(flat)}

    # 4) 二浪回撤过深（跌破一浪起点）→ 结构不合格
    bars = ramp(60, base=10.0, amp=0.3, vol=1000.0, dt0="2026-05-01")
    from datetime import date, timedelta
    d0 = date.fromisoformat("2026-05-01")
    def push(seq, o, h, l, c, v, day_offset):
        d = (d0 + timedelta(days=day_offset)).isoformat()
        seq.append(mk(o, h, l, c, v, d))
    k = 60
    for args in [(15.0, 15.5, 14.9, 15.4, 1200), (15.4, 16.5, 15.3, 16.4, 1400),
                 (16.4, 17.5, 16.3, 17.4, 1600), (17.4, 18.5, 17.3, 18.4, 1800),
                 (18.5, 19.5, 18.3, 19.4, 2000)]:
        push(bars, *args, k); k += 1
    # 回撤到 8.0（深于起点 L0≈9）
    for args in [(19.4, 19.4, 10.0, 12.0, 700), (12.0, 12.0, 9.5, 10.5, 650),
                 (10.5, 10.5, 8.5, 9.0, 600), (9.0, 9.5, 8.0, 8.4, 550),
                 (8.4, 9.8, 8.4, 9.7, 500)]:
        push(bars, *args, k); k += 1
    out["wave2_too_deep"] = {"daily": bars, "expect": ev(bars)}

    # 5) 仓位边界（独立 position_size 用例组）
    sizing_cases = [
        {"equity": 1_000_000.0, "risk_pct": 0.01, "entry_price": 20.0, "stop_price": 19.0},
        {"equity": 1_000_000.0, "risk_pct": 0.01, "entry_price": 20.0, "stop_price": 20.0},  # 无止损
        {"equity": 0.0, "risk_pct": 0.01, "entry_price": 20.0, "stop_price": 19.0},  # 资金非正
        {"equity": 1_000_000.0, "risk_pct": 1.5, "entry_price": 20.0, "stop_price": 19.0},  # 风险比例越界
        {"equity": 1_000_000.0, "risk_pct": 0.01, "entry_price": 20.5, "stop_price": 19.5,
         "max_position_pct": 0.10},  # 单票上限截断
    ]
    out["sizing"] = [{"args": c, "expect": wave3.position_size(**c)} for c in sizing_cases]

    # 6) pearson 边界
    out["pearson"] = [
        {"xs": [1, 2, 3, 4, 5], "ys": [2, 4, 6, 8, 10], "min_overlap": 3,
         "expect": wave3.pearson([1, 2, 3, 4, 5], [2, 4, 6, 8, 10], min_overlap=3)},
        {"xs": [1, 2, 3], "ys": [1, 1, 1], "min_overlap": 3,
         "expect": wave3.pearson([1, 2, 3], [1, 1, 1], min_overlap=3)},  # 零方差
        {"xs": [1, 2], "ys": [1, 2], "min_overlap": 3,
         "expect": wave3.pearson([1, 2], [1, 2], min_overlap=3)},  # 样本不足
    ]
    return out


def build_portfolio(src, equity, risk):
    """组合层：3 只候选（同一突破模式，日收益高度相关）→ 高相关缩放分支。"""
    items = []
    returns = {}
    # 3 只候选：突破序列 + 微小的收益差异（保持高相关 ρ≈1）
    for idx, sym in enumerate(["CAND01", "CAND02", "CAND03"]):
        daily = make_breakout_sequence(base=10.0, dt0="2026-01-01")
        # 让三只收益序列相近但非完全相同（避免零方差），用同一份作周/月K
        items.append({"symbol": sym, "name": sym,
                      "daily": daily, "weekly": daily, "monthly": daily})
        prev = None
        rmap = {}
        for j, r in enumerate(daily):
            c = r["close"] * (1.0 + 0.001 * idx * (j % 3))
            if prev is not None and prev > 0:
                rmap[r["dt"]] = c / prev - 1.0
            prev = c
        returns[sym] = rmap

    result = wave3.evaluate_portfolio(items, equity=equity, risk_pct=risk,
                                      returns_by_symbol=returns)
    # 完整 result 较大，保留 portfolio / correlation 摘要 + 每票 compact verdict
    compact = []
    for a in result["results"]:
        compact.append({
            "symbol": a["symbol"], "verdict": a["verdict"],
            "suggested_shares": a["sizing"].get("suggested_shares"),
            "suggested_lots": a["sizing"].get("suggested_lots"),
            "suggested_risk_amount": a["sizing"].get("suggested_risk_amount"),
            "scale_down": a["sizing"].get("scale_down"),
        })
    return {
        "items": items,
        "returns": returns,
        "expect": {
            "scanned": result["scanned"], "candidates": result["candidates"],
            "portfolio": result["portfolio"],
            "correlation": result["correlation"],
            "results_compact": compact,
        },
    }


if __name__ == "__main__":
    main()

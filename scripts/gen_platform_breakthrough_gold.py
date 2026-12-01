"""生成 platform_breakthrough 平台突破+多周期箱体金标（W250 / scan_market 阶段3收尾）。

从 w241_gold.json 的真实日K（3 股）出发，用 Python 生产模块：
  mystery.core.indicators.enrich_indicators   （指标列：MA20/MACD/MACD_Signal/量比/MACD_信号）
  mystery.core.mystery_rules.MysteryLogic     （platform_breakthrough_analysis / _analyze_cycle_box）
产出金标。Rust 侧 mystery-core::platform_breakthrough 逐字段对拍。

输入列：日K经 enrich_indicators 后的 DataFrame（中文列）+ 周/月线重采样（high/low/close）。
输出：rust/crates/mystery-core/tests/fixtures/platform_breakthrough_gold.json
"""
import json
import sys
from pathlib import Path

import numpy as np
import pandas as pd

ROOT = Path(__file__).resolve().parents[1]
sys.path.insert(0, str(ROOT))

from mystery.core import indicators as ind  # noqa: E402
from mystery.core.mystery_rules import MysteryLogic  # noqa: E402

FIXTURE = ROOT / "rust/crates/mystery-core/tests/fixtures/w241_gold.json"
OUT = ROOT / "rust/crates/mystery-core/tests/fixtures/platform_breakthrough_gold.json"

logic = MysteryLogic()

# Rust analyze_platform/主入口所需列（含自适应平台的高/开/换手、固定的 MA20/量比/MACD_信号）
SERIES_COLS = [
    "收盘价", "最高价", "最低价", "开盘价", "成交量", "换手率",
    "MA20", "量比", "MACD", "MACD_Signal", "MACD_信号",
]


def build_df(rows):
    """w241 日K → 指标 DataFrame（与生产 analyze_one_stock 同口径）。"""
    df = pd.DataFrame({
        "收盘价": [float(r["close"]) for r in rows],
        "最高价": [float(r["high"]) for r in rows],
        "最低价": [float(r["low"]) for r in rows],
        "开盘价": [float(r["open"]) for r in rows],
        "成交量": [float(r["volume"]) for r in rows],
        "换手率": [float(r.get("turn") or 0.0) for r in rows],
        "涨跌幅": [0.0] + [
            (float(rows[i]["close"]) / float(rows[i - 1]["close"]) - 1.0) * 100.0
            if float(rows[i - 1]["close"]) else 0.0
            for i in range(1, len(rows))
        ],
    })
    return ind.enrich_indicators(df)


def resample_bars(rows, freq):
    """日K → 周/月线 OHLCV（与 analyze.py::resample_bars 同口径：W-FRI / ME）。"""
    df = pd.DataFrame({
        "date": pd.to_datetime([r["date"] for r in rows]),
        "open": [float(r["open"]) for r in rows],
        "high": [float(r["high"]) for r in rows],
        "low": [float(r["low"]) for r in rows],
        "close": [float(r["close"]) for r in rows],
        "volume": [float(r["volume"]) for r in rows],
    }).set_index("date")
    rule = "W-FRI" if freq == "1w" else "ME"
    agg = df.resample(rule).agg({
        "open": "first", "high": "max", "low": "min",
        "close": "last", "volume": "sum",
    }).dropna(subset=["close"])
    return agg


def series(df):
    """抽取 Rust 所需列 → JSON（NaN→None）。"""
    out = {}
    for c in SERIES_COLS:
        vals = df[c].tolist() if c in df.columns else [None] * len(df)
        out[c] = [
            None if (v is None or (isinstance(v, float) and not np.isfinite(v)))
            else (int(v) if isinstance(v, (int, np.integer)) else float(v))
            for v in vals
        ]
    return out


def cycle_series(agg):
    """周/月线 → {high,low,close}（NaN→None）。"""
    return {
        "high": [None if pd.isna(v) else float(v) for v in agg["high"].tolist()],
        "low": [None if pd.isna(v) else float(v) for v in agg["low"].tolist()],
        "close": [None if pd.isna(v) else float(v) for v in agg["close"].tolist()],
    }


def scrub(v):
    """Python dict → JSON 安全（NaN/Inf → None，np 标量 → python）。"""
    if isinstance(v, dict):
        return {str(k): scrub(x) for k, x in v.items()}
    if isinstance(v, (list, tuple)):
        return [scrub(x) for x in v]
    if isinstance(v, (bool,)):
        return v
    if isinstance(v, (int, np.integer)):
        return int(v)
    if isinstance(v, (float, np.floating)):
        f = float(v)
        return None if not np.isfinite(f) else f
    if v is None:
        return None
    return str(v)


def synth_dates(n, start="2024-01-01"):
    """生成 n 个合法工作日日期字符串（跳过周末）。"""
    return [d.strftime("%Y-%m-%d") for d in
            pd.bdate_range(start=start, periods=n)]


def case(name, rows, code, with_cycles=True):
    df = build_df(rows)
    s = series(df)
    expect = logic.platform_breakthrough_analysis(
        df, stock_code=code,
        weekly_data=resample_bars(rows, "1w") if with_cycles else None,
        monthly_data=resample_bars(rows, "1M") if with_cycles else None,
    )
    rec = {"series": s, "code": code, "expect": scrub(expect)}
    if with_cycles:
        rec["weekly"] = cycle_series(resample_bars(rows, "1w"))
        rec["monthly"] = cycle_series(resample_bars(rows, "1M"))
    else:
        rec["weekly"] = None
        rec["monthly"] = None
    return rec


def main():
    src = json.load(open(FIXTURE))
    gold = {"cases": {}}

    # 1) 真实 3 股（含周/月箱体）
    for sym, rows in src["bars"].items():
        gold["cases"][sym] = case(sym, rows, sym, with_cycles=True)

    # 2) 真实股无周/月（weekly_data/monthly_data=None 分支）
    gold["cases"]["600312_nocycle"] = case(
        "600312_nocycle", src["bars"]["600312.SH"], "600312.SH", with_cycles=False)

    # 3) 合成：横盘缩量（触发买横/横盘整理）
    flat = []
    fdates = synth_dates(120)
    for i in range(120):
        c = 10.0 + (i % 5) * 0.02
        flat.append({
            "date": fdates[i],
            "open": c * 0.999, "high": c * 1.01, "low": c * 0.99,
            "close": c, "volume": 1000.0 * (0.8 if i >= 115 else 1.0),
            "amount": c * 1000.0, "turn": 2.0,
        })
    gold["cases"]["SYN_flat"] = case("SYN_flat", flat, "600519.SH", with_cycles=True)

    # 4) 合成：放量突破上行（触发放量突破/自适应突破）
    up = []
    udates = synth_dates(120)
    for i in range(120):
        c = 10.0 * (1.01 ** i)
        up.append({
            "date": udates[i],
            "open": c * 0.99, "high": c * 1.02, "low": c * 0.985,
            "close": c, "volume": 1000.0 * (2.5 if i >= 115 else 1.0),
            "amount": c * 1000.0, "turn": 4.0,
        })
    gold["cases"]["SYN_up_breakout"] = case("SYN_up_breakout", up, "300436.SZ", with_cycles=True)

    # 5) 合成：数据不足 30 日（自适应平台降级）
    gold["cases"]["SYN_short"] = case(
        "SYN_short", src["bars"]["600312.SH"][:25], "600312.SH", with_cycles=True)

    OUT.write_text(json.dumps(gold, ensure_ascii=False, indent=1))
    print(f"wrote {OUT} ({OUT.stat().st_size} bytes)")
    for k, v in gold["cases"].items():
        e = v["expect"]
        print(f"  {k}: 状态={e.get('平台状态')} 突破={e.get('突破信号')} "
              f"买横={e.get('买横信号')} 周箱={bool(e.get('周线箱体'))} 月箱={bool(e.get('月线箱体'))}")


if __name__ == "__main__":
    main()

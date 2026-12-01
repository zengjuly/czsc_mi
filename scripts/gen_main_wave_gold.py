"""生成 mystery_rules 主升浪展示规则金标（W248）。

从 w241_gold.json 的真实日K（3 股）出发，用 Python 生产模块：
  mystery.core.indicators.enrich_indicators   （指标列）
  mystery.core.mystery_rules.MysteryLogic     （main_bull_wave_analysis / main_bull_wave_checklist）
产出金标。Rust 侧 mystery-core::main_wave 逐字段对拍。

输入列（喂给两个方法的 DataFrame）：
  收盘价/最高价/最低价/成交量/换手率/涨跌幅 + MA5/MA20/MA60/MACD/MACD_Signal/RSI/量比（由 indicators 生成）

输出：rust/crates/mystery-core/tests/fixtures/main_wave_gold.json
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
OUT = ROOT / "rust/crates/mystery-core/tests/fixtures/main_wave_gold.json"

logic = MysteryLogic()

COLS = [
    "收盘价", "最高价", "最低价", "成交量", "换手率", "涨跌幅",
    "MA5", "MA20", "MA60", "MACD", "MACD_Signal", "RSI", "量比",
]


def build_df(rows):
    """w241 日K → 指标 DataFrame（与生产 analyze_one_stock 同口径）。"""
    df = pd.DataFrame({
        "收盘价": [float(r["close"]) for r in rows],
        "最高价": [float(r["high"]) for r in rows],
        "最低价": [float(r["low"]) for r in rows],
        "成交量": [float(r["volume"]) for r in rows],
        "换手率": [float(r.get("turn") or 0.0) for r in rows],
        "涨跌幅": [0.0] + [
            (float(rows[i]["close"]) / float(rows[i - 1]["close"]) - 1.0) * 100.0
            if float(rows[i - 1]["close"]) else 0.0
            for i in range(1, len(rows))
        ],
    })
    df = ind.enrich_indicators(df)
    return df


def series(df):
    """抽取两个 Rust 函数所需列 → JSON（NaN→None）。"""
    out = {}
    for c in COLS:
        vals = df[c].tolist() if c in df.columns else [None] * len(df)
        out[c] = [None if (v is None or (isinstance(v, float) and not np.isfinite(v))) else float(v)
                  for v in vals]
    return out


def scrub(v):
    """Python dict → JSON 安全（NaN/Inf → None，np 标量 → python）。"""
    if isinstance(v, dict):
        return {str(k): scrub(x) for k, x in v.items()}
    if isinstance(v, (list, tuple)):
        return [scrub(x) for x in v]
    if isinstance(v, (bool,)):
        return v
    if isinstance(v, (int,)):
        return v
    if isinstance(v, (float, np.floating)):
        f = float(v)
        return None if not np.isfinite(f) else f
    if v is None:
        return None
    return str(v)


def case(name, rows, industry_trend):
    df = build_df(rows)
    s = series(df)
    analysis = logic.main_bull_wave_analysis(df)
    checklist = logic.main_bull_wave_checklist(df, industry_trend=industry_trend)
    return {
        "series": s,
        "industry_trend": industry_trend,
        "expect_analysis": scrub(analysis),
        "expect_checklist": scrub(checklist),
    }


def main():
    src = json.load(open(FIXTURE))
    gold = {"cases": {}, "insufficient": None}

    # 1) 真实 3 股（三种行业趋势取值）
    trends = {"600312.SH": True, "300436.SZ": False, "920839.BJ": None}
    for sym, rows in src["bars"].items():
        gold["cases"][sym] = case(sym, rows, trends[sym])

    # 2) 合成：复用 600312 尾部截短 + 构造趋势注入，覆盖各分支
    base = src["bars"]["600312.SH"]
    # 短序列（数据不足 60/20 日）
    gold["insufficient"] = case("insufficient", base[:45], True)

    # 3) 恒正涨跌幅 + 放量 + 突破平台（触发 checklist 多项 True）
    up = []
    for i in range(120):
        c = 10.0 * (1.01 ** i)
        up.append({
            "date": f"2024-01-{i+1:02d}" if i < 28 else f"2024-02-{i-27:02d}",
            "open": c * 0.99, "high": c * 1.02, "low": c * 0.985,
            "close": c, "volume": 1000.0 * (2.5 if i >= 115 else 1.0),
            "amount": c * 1000.0, "turn": 3.0,
        })
    gold["cases"]["SYN_up_breakout"] = case("SYN_up_breakout", up, True)

    # 4) 下跌横盘缩量（触发观望 / 空中加油边界）
    down = []
    for i in range(120):
        c = 20.0 - i * 0.05
        down.append({
            "date": f"2023-01-{i+1:02d}" if i < 28 else f"2023-02-{i-27:02d}",
            "open": c + 0.1, "high": c + 0.2, "low": c - 0.2,
            "close": c, "volume": 1000.0 * (0.5 if i >= 115 else 1.0),
            "amount": c * 1000.0, "turn": 1.0,
        })
    gold["cases"]["SYN_down_shrink"] = case("SYN_down_shrink", down, False)

    OUT.write_text(json.dumps(gold, ensure_ascii=False, indent=1))
    print(f"wrote {OUT} ({OUT.stat().st_size} bytes)")
    for k, v in gold["cases"].items():
        ac = v["expect_analysis"].get("主升浪状态")
        ck = v["expect_checklist"].get("满足数量")
        print(f"  {k}: analysis={ac} checklist_satisfied={ck}")


if __name__ == "__main__":
    main()

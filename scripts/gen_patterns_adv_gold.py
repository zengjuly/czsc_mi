"""生成 patterns_adv 高信噪比形态金标（W251 / scan_market 阶段4第1批）。

从 w241_gold.json 的真实日K（3 股）出发，用 Python 生产模块
mystery.core.patterns_adv 的三个函数产出金标：
  detect_bullish_engulfing / detect_gap / detect_low_ground_volume
Rust 侧 mystery-core::patterns_adv 逐字段对拍。

输入：List[Bar]（open/high/low/close/volume，直接吃裸K，无需 enrich）。
输出：rust/crates/mystery-core/tests/fixtures/patterns_adv_gold.json
"""
import json
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
sys.path.insert(0, str(ROOT))

from mystery.core import patterns_adv as pa  # noqa: E402

FIXTURE = ROOT / "rust/crates/mystery-core/tests/fixtures/w241_gold.json"
OUT = ROOT / "rust/crates/mystery-core/tests/fixtures/patterns_adv_gold.json"

from mystery.core.models import Bar  # noqa: E402


def to_bars(rows):
    """w241 日K → List[Bar]（fields 对齐 models.Bar）。"""
    return [
        Bar(dt=r["date"], open=float(r["open"]), high=float(r["high"]), low=float(r["low"]),
            close=float(r["close"]), volume=float(r["volume"]))
        for r in rows
    ]


def case(name, bars):
    return {
        "name": name,
        "bars": [
            {"open": b.open, "high": b.high, "low": b.low,
             "close": b.close, "volume": b.volume}
            for b in bars
        ],
        "expect_engulf": pa.detect_bullish_engulfing(bars),
        "expect_gap": pa.detect_gap(bars),
        "expect_lowvol": pa.detect_low_ground_volume(bars),
    }


def main():
    src = json.load(open(FIXTURE))
    gold = {"cases": {}}

    # 1) 真实 3 股（1200 根全量）
    for sym, rows in src["bars"].items():
        gold["cases"][sym] = case(sym, to_bars(rows))

    # 2) 合成：强势反包阳（昨阴今阳 + 吞没 + 放量 + 站上MA5）
    eng = []
    for i in range(80):
        c = 10.0 + i * 0.01
        eng.append(Bar(dt=f"d{i}", open=c - 0.05, high=c + 0.15, low=c - 0.1, close=c, volume=1000.0))
    # 末尾构造昨阴今阳吞没放量
    eng[-2] = Bar(dt="d78", open=11.0, high=11.05, low=9.5, close=9.6, volume=1000.0)
    eng[-1] = Bar(dt="d79", open=9.5, high=12.0, low=9.4, close=11.5, volume=3000.0)
    gold["cases"]["SYN_engulf"] = case("SYN_engulf", eng)

    # 3) 合成：向上跳空缺口（横盘后跳空 → 突破）
    gap = []
    for i in range(60):
        c = 10.0 + (i % 3) * 0.02
        gap.append(Bar(dt=f"d{i}", open=c, high=c + 0.05, low=c - 0.05, close=c, volume=1000.0))
    # 缺口前 40 根窄幅横盘（high/low 已在 10±0.05），第 61 根跳空 >1%
    gap.append(Bar(dt="d60", open=10.3, high=10.4, low=10.25, close=10.35, volume=1200.0))
    for i in range(3):
        gap.append(Bar(dt="d60", open=10.35, high=10.5, low=10.32, close=10.45, volume=1000.0))
    gold["cases"]["SYN_gap_breakout"] = case("SYN_gap_breakout", gap)

    # 4) 合成：噪声缺口（跳空 <1%，被闸门过滤）
    noise = []
    for i in range(50):
        c = 10.0 + i * 0.01
        noise.append(Bar(dt=f"d{i}", open=c, high=c + 0.05, low=c - 0.05, close=c, volume=1000.0))
    # 最近跳空 0.5%（<1%）
    noise.append(Bar(dt="d50", open=10.55, high=10.6, low=10.5, close=10.56, volume=1000.0))
    gold["cases"]["SYN_gap_noise"] = case("SYN_gap_noise", noise)

    # 5) 合成：低位地量（回撤≥15% + 近20日地量 + MA20<MA60）
    lowv = []
    for i in range(120):
        c = 20.0 - i * 0.1  # 从20跌到8，末价8 vs hi120=20 → 回撤60%
        lowv.append(Bar(dt=f"d{i}", open=c + 0.1, high=c + 0.2, low=c - 0.2, close=c, volume=1000.0))
    # 末尾地量：最后一根量极低，且近20日均量 < 60日均量
    for j in range(1, 21):
        lowv[-j] = Bar(dt=lowv[-j].dt, open=lowv[-j].open, high=lowv[-j].high, low=lowv[-j].low,
                       close=lowv[-j].close, volume=100.0)
    lowv[-1] = Bar(dt=lowv[-1].dt, open=lowv[-1].open, high=lowv[-1].high, low=lowv[-1].low,
                   close=lowv[-1].close, volume=90.0)
    gold["cases"]["SYN_low_volume"] = case("SYN_low_volume", lowv)

    # 6) 数据不足（<2 / <3 / <60 根）
    gold["cases"]["SYN_short2"] = case("SYN_short2", to_bars(src["bars"]["600312.SH"][:2]))
    gold["cases"]["SYN_short3"] = case("SYN_short3", to_bars(src["bars"]["600312.SH"][:3]))
    gold["cases"]["SYN_short60"] = case("SYN_short60", to_bars(src["bars"]["600312.SH"][:50]))

    OUT.write_text(json.dumps(gold, ensure_ascii=False, indent=1))
    print(f"wrote {OUT} ({OUT.stat().st_size} bytes)")
    for k, v in gold["cases"].items():
        e, g, l = v["expect_engulf"], v["expect_gap"], v["expect_lowvol"]
        print(f"  {k}: engulf={e['hit']} gap={g['gap_type']}({g['hit']}) lowvol={l['hit']}")


if __name__ == "__main__":
    main()

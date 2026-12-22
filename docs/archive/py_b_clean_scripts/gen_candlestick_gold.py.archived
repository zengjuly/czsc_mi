"""生成 candlestick 形态识别金标（W244）。

从 w241_gold.json 的真实日K出发：
- 日K：取最近 120 根（lookback=60 + 前置 60）跑 detect_combo_patterns；
- 周K：由完整日K按自然周重采样后取最近 120 根；
- 一致性校验：完整 1200 根 vs 截断 120 根，检测结果必须一致（证明截断无损）；
- 合成用例：人工构造触发全部 14 个检测器的序列，确保每个检测器都被覆盖。

输出 fixture 到 mystery-core/tests/fixtures/candlestick_gold.json。
"""
import json
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
sys.path.insert(0, str(ROOT))

from mystery.core.candlestick_patterns import (
    detect_combo_patterns, PATTERN_CODES,
)

SRC = ROOT / "rust/crates/mystery-core/tests/fixtures/w241_gold.json"
OUT = ROOT / "rust/crates/mystery-core/tests/fixtures/candlestick_gold.json"


class Bar:
    """detect_combo_patterns 只需要属性访问；_date 读 dt。"""
    __slots__ = ("open", "high", "low", "close", "volume", "dt")

    def __init__(self, d):
        self.open = float(d["open"])
        self.high = float(d["high"])
        self.low = float(d["low"])
        self.close = float(d["close"])
        self.volume = float(d["volume"])
        self.dt = str(d.get("date", ""))

    def as_dict(self):
        return {"open": self.open, "high": self.high, "low": self.low,
                "close": self.close, "volume": self.volume, "date": self.dt}


def to_bars(rows):
    return [Bar(r) for r in rows]


def weekly_from_daily(rows):
    """按自然周（ISO week）重采样：open 周首，high/low 极值，close 周末，volume 求和。"""
    import datetime
    buckets = {}
    order = []
    for r in rows:
        d = datetime.date.fromisoformat(str(r["date"])[:10])
        key = d.isocalendar()[:2]  # (year, week)
        if key not in buckets:
            buckets[key] = {
                "date": str(r["date"])[:10], "open": r["open"],
                "high": r["high"], "low": r["low"], "close": r["close"],
                "volume": r["volume"],
            }
            order.append(key)
        else:
            b = buckets[key]
            b["high"] = max(b["high"], r["high"])
            b["low"] = min(b["low"], r["low"])
            b["close"] = r["close"]
            b["volume"] += r["volume"]
    return [buckets[k] for k in order]


def main():
    src = json.loads(SRC.read_text())
    all_bars = src["bars"]
    fixture = {"patterns": list(PATTERN_CODES), "cases": {}}

    for sym, rows in all_bars.items():
        full = to_bars(rows)
        # 一致性校验：完整 vs 截断120根
        daily_full = detect_combo_patterns(full, period="daily", lookback=60)
        tail_rows = rows[-120:]
        daily_tail = detect_combo_patterns(to_bars(tail_rows), period="daily", lookback=60)
        assert daily_full["hits"] == daily_tail["hits"], (
            f"{sym} 日K 完整 vs 截断 hits 不一致")
        assert daily_full["summary"] == daily_tail["summary"], (
            f"{sym} 日K summary 不一致")

        # 周K
        wk_rows = weekly_from_daily(rows)
        wk_bars = to_bars(wk_rows)
        weekly_full = detect_combo_patterns(wk_bars, period="weekly", lookback=60)
        wk_tail = wk_rows[-120:]
        weekly_tail = detect_combo_patterns(to_bars(wk_tail), period="weekly", lookback=60)
        assert weekly_full["hits"] == weekly_tail["hits"], (
            f"{sym} 周K 完整 vs 截断 hits 不一致")

        fixture["cases"][sym] = {
            "daily_bars": [b.as_dict() for b in daily_tail_bars] if False else [b.as_dict() for b in to_bars(tail_rows)],
            "daily_expect": daily_tail,
            "weekly_bars": [b.as_dict() for b in to_bars(wk_tail)],
            "weekly_expect": weekly_tail,
        }
        print(f"{sym}: 日K命中 {daily_tail['n_hits']}, 周K命中 {weekly_tail['n_hits']}, "
              f"日K摘要={daily_tail['summary'][:60]}")

    # ---- 合成用例：逐个触发全部检测器 ----
    synth = build_synthetic_cases()
    fixture["synthetic"] = synth
    hit_codes = set()
    for name, case in synth.items():
        res = case["expect"]
        for h in res["hits"]:
            hit_codes.add(h["code"])
        print(f"synth[{name}]: {res['n_hits']} hits -> "
              f"{[h['code'] for h in res['hits']]}")

    missing = set(PATTERN_CODES) - hit_codes
    print(f"未覆盖检测器: {sorted(missing) if missing else '无（全部覆盖）'}")

    OUT.write_text(json.dumps(fixture, ensure_ascii=False, indent=1))
    print(f"写入 {OUT} ({OUT.stat().st_size} bytes)")


def build_synthetic_cases():
    """构造能触发各形态的 K 线；每个用例单独测一个或几个形态。"""
    cases = {}

    def mk(o, h, l, c, v, dt):
        return {"open": float(o), "high": float(h), "low": float(l),
                "close": float(c), "volume": float(v), "date": dt}

    # 基础：一段缓涨序列作为背景（给 high_pos/pct_chg 用）
    def ramp(n, base=10.0, step=0.1, vol=1000.0):
        out = []
        for i in range(n):
            c = base + step * i
            out.append(mk(c - 0.05, c + 0.15, c - 0.15, c,
                          vol + i * 2, f"2026-01-{i+1:02d}"))
        return out

    # 多方炮：两阳夹一阴，第三阳放量创新高
    b = ramp(30)
    b += [
        mk(12.0, 12.4, 11.9, 12.3, 1000, "2026-02-01"),  # 阳
        mk(12.3, 12.35, 11.95, 12.0, 800, "2026-02-02"),   # 阴
        mk(12.1, 13.0, 12.05, 12.9, 1600, "2026-02-03"),   # 阳放量新高
    ]
    cases["duofangpao"] = {"bars": b, "expect": detect_combo_patterns(
        to_bars(b), period="daily", enabled=["duofangpao"], lookback=60)}

    # 仙人指路：上涨初期长上影小实体阳线，站上MA20，位置<0.85
    b = ramp(40, base=10.0, step=0.08)
    last = b[-1]["close"]
    b.append(mk(last, last + 1.5, last - 0.05, last + 0.10, 1200, "2026-03-01"))
    cases["xianrenzhilu"] = {"bars": b, "expect": detect_combo_patterns(
        to_bars(b), period="daily", enabled=["xianrenzhilu"], lookback=60)}

    # 射击之星：高位长上影小实体
    b = ramp(40, base=10.0, step=0.5)  # 近20日涨幅大
    last = b[-1]["close"]
    b.append(mk(last, last + 2.0, last - 0.05, last + 0.05, 1200, "2026-04-01"))
    cases["shejizhixing"] = {"bars": b, "expect": detect_combo_patterns(
        to_bars(b), period="daily", enabled=["shejizhixing"], lookback=60)}

    # 早晨之星：大阴 + 小星 + 大阳深入过半
    b = ramp(30)
    b += [
        mk(13.0, 13.1, 11.5, 11.6, 1200, "2026-05-01"),  # 大阴
        mk(11.6, 11.75, 11.5, 11.5, 500, "2026-05-02"),   # 小星 重心下移
        mk(11.8, 13.2, 11.75, 13.0, 1500, "2026-05-03"),  # 大阳深入过半
    ]
    cases["zaochenzhixing"] = {"bars": b, "expect": detect_combo_patterns(
        to_bars(b), period="daily", enabled=["zaochenzhixing"], lookback=60)}

    # 黄昏之星：大阳 + 小星 + 大阴
    b = ramp(30)
    b += [
        mk(11.5, 13.1, 11.45, 13.0, 1200, "2026-06-01"),  # 大阳
        mk(13.0, 13.15, 12.9, 13.05, 500, "2026-06-02"),   # 小星 重心不降(>c(a))
        mk(13.0, 13.1, 11.6, 11.7, 1500, "2026-06-03"),   # 大阴深入过半
    ]
    cases["huanghunzhixing"] = {"bars": b, "expect": detect_combo_patterns(
        to_bars(b), period="daily", enabled=["huanghunzhixing"], lookback=60)}

    # 红三兵：三连阳收盘抬高、开盘落前实体内
    b = ramp(30)
    b += [
        mk(12.0, 12.4, 11.95, 12.3, 1000, "2026-07-01"),
        mk(12.2, 12.6, 12.15, 12.5, 1100, "2026-07-02"),
        mk(12.4, 12.8, 12.35, 12.7, 1200, "2026-07-03"),
    ]
    cases["hongsanbing"] = {"bars": b, "expect": detect_combo_patterns(
        to_bars(b), period="daily", enabled=["hongsanbing"], lookback=60)}

    # 三只乌鸦：三连阴收盘降低
    b = ramp(30)
    b += [
        mk(13.0, 13.1, 12.5, 12.6, 1000, "2026-08-01"),
        mk(12.6, 12.7, 12.1, 12.2, 1100, "2026-08-02"),
        mk(12.2, 12.3, 11.7, 11.8, 1200, "2026-08-03"),
    ]
    cases["sanzhiwuya"] = {"bars": b, "expect": detect_combo_patterns(
        to_bars(b), period="daily", enabled=["sanzhiwuya"], lookback=60)}

    # 锤头线：下跌末端长下影小实体
    b = ramp(30)
    b += [
        mk(13.0, 13.1, 12.6, 12.7, 1000, "2026-09-01"),
        mk(12.7, 12.8, 12.3, 12.4, 1000, "2026-09-02"),
        mk(12.4, 12.5, 11.0, 12.35, 1200, "2026-09-03"),  # 长下影小实体
    ]
    cases["chuitouxian"] = {"bars": b, "expect": detect_combo_patterns(
        to_bars(b), period="daily", enabled=["chuitouxian"], lookback=60)}

    # 看涨吞没 / 看跌吞没
    b = ramp(30)
    b += [mk(12.5, 12.6, 12.0, 12.1, 1000, "2026-10-01"),  # 阴
          mk(12.0, 12.9, 11.95, 12.8, 1200, "2026-10-02")]  # 阳包阴
    cases["kanzhangtunmo"] = {"bars": b, "expect": detect_combo_patterns(
        to_bars(b), period="daily", enabled=["kanzhangtunmo"], lookback=60)}
    b = ramp(30)
    b += [mk(12.0, 12.6, 11.95, 12.8, 1000, "2026-11-01"),  # 阳
          mk(12.8, 12.9, 11.9, 12.0, 1200, "2026-11-02")]   # 阴包阳
    cases["kandietunmo"] = {"bars": b, "expect": detect_combo_patterns(
        to_bars(b), period="daily", enabled=["kandietunmo"], lookback=60)}

    # 跳空多方炮：ramp 末端 high≈13.05，首阳 low=13.2 形成向上缺口
    b = ramp(30)
    b += [
        mk(13.3, 13.6, 13.2, 13.5, 1000, "2026-12-01"),  # 首阳 跳空(low 13.2 > prev high 13.05)
        mk(13.5, 13.55, 13.2, 13.3, 800, "2026-12-02"),   # 阴回踩不补缺
        mk(13.3, 14.0, 13.3, 13.9, 1600, "2026-12-03"),   # 阳创新高
    ]
    cases["gap_duofangpao"] = {"bars": b, "expect": detect_combo_patterns(
        to_bars(b), period="daily", enabled=["gap_duofangpao"], lookback=60)}

    # 两阳夹两阴
    b = ramp(30)
    b += [
        mk(12.0, 12.4, 11.95, 12.3, 1000, "2027-01-01"),  # 阳
        mk(12.3, 12.35, 12.0, 12.1, 500, "2027-01-02"),   # 阴缩量
        mk(12.1, 12.15, 11.9, 12.0, 450, "2027-01-03"),   # 阴缩量
        mk(12.0, 12.9, 11.95, 12.8, 1500, "2027-01-04"),  # 阳创新高
    ]
    cases["liangyang_liangyin"] = {"bars": b, "expect": detect_combo_patterns(
        to_bars(b), period="daily", enabled=["liangyang_liangyin"], lookback=60)}

    # 叠叠多方炮（5根：阳阴阳阴阳）
    b = ramp(30)
    b += [
        mk(12.0, 12.3, 11.95, 12.2, 1000, "2027-02-01"),
        mk(12.2, 12.25, 12.05, 12.1, 800, "2027-02-02"),
        mk(12.1, 12.5, 12.05, 12.4, 1100, "2027-02-03"),
        mk(12.4, 12.45, 12.2, 12.25, 900, "2027-02-04"),
        mk(12.25, 12.7, 12.2, 12.6, 1400, "2027-02-05"),
    ]
    cases["diedie_duofangpao"] = {"bars": b, "expect": detect_combo_patterns(
        to_bars(b), period="daily", enabled=["diedie_duofangpao"], lookback=60)}

    # 多方炮蓄势（最新一根）
    b = ramp(30)
    b += [
        mk(12.0, 12.5, 11.95, 12.4, 2000, "2027-03-01"),  # 首阳放量有力
        mk(12.4, 12.45, 12.2, 12.25, 800, "2027-03-02"),  # 缩量小阴（实体 0.15 < 首阳一半）
        mk(12.25, 12.4, 12.2, 12.35, 700, "2027-03-03"),  # 缩量小阳（最新）
    ]
    cases["duofangpao_pending"] = {"bars": b, "expect": detect_combo_patterns(
        to_bars(b), period="daily", enabled=["duofangpao_pending"], lookback=60)}

    return cases


if __name__ == "__main__":
    main()

"""生成 yearline_wave 250 日线主升浪金标。

从 w241_gold.json 的真实日K（3 股 × 1200 根）出发，用 Python 生产模块
mystery.core.yearline_wave 的 evaluate/compact 产出金标：
- 真实 3 股默认参数（完整 evaluate + compact）
- 参数覆盖用例：触发 flat/chase/stop/liq/cross/cluster 各判定分支
- 数据不足用例

输出：rust/crates/mystery-core/tests/fixtures/yearline_wave_gold.json
"""
import json
import sys
from datetime import date, timedelta
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
sys.path.insert(0, str(ROOT))

from mystery.core import yearline_wave as yw  # noqa: E402

FIXTURE = ROOT / "rust/crates/mystery-core/tests/fixtures/w241_gold.json"
OUT = ROOT / "rust/crates/mystery-core/tests/fixtures/yearline_wave_gold.json"


def to_records(rows):
    """w241 日K → yearline 归一输入（含 amount）。"""
    out = []
    for r in rows:
        out.append({
            "dt": r["date"],
            "open": float(r["open"]), "high": float(r["high"]),
            "low": float(r["low"]), "close": float(r["close"]),
            "volume": float(r["volume"]), "amount": float(r["amount"]),
        })
    return out


def scrub(v):
    """把 evaluate 结果里的 None/浮点规整为 JSON 安全值（本身已可序列化）。"""
    return v


def main():
    src = json.load(open(FIXTURE))
    gold = {"cases": {}, "overrides": {}, "compact": {}, "insufficient": None}

    # 1) 真实 3 股默认参数
    for sym, rows in src["bars"].items():
        recs = to_records(rows)
        ctx = {"symbol": sym, "name": sym[:6]}
        a = yw.evaluate(recs, params=None, context=ctx)
        gold["cases"][sym] = {"bars": recs, "context": ctx, "params": {}, "expect": scrub(a)}
        gold["compact"][sym] = yw.compact(a)

    # 2) 参数覆盖（复用 600312.SH 的真实日K，触发各分支）
    base_sym = "600312.SH"
    recs = to_records(src["bars"][base_sym])
    ctx = {"symbol": base_sym, "name": base_sym[:6]}
    overrides = {
        "cross_ma10": {"CROSS_MA": 10},
        "cross_ma20": {"CROSS_MA": 20},
        "cross_aux5": {"CROSS_MA_AUX": 5},
        "flat_strict": {"FLAT_TOL": 0.000001},
        "flat_relax": {"FLAT_TOL": 0.5, "BASE_QTL_MAX": 1.0},
        "chase_strict": {"CHASE_MA250_MAX": -1.0},
        "stop_break_easy": {"STOP_BREAK": -1.0},
        "stop_consec1": {"STOP_CONSEC_DAYS": 1, "STOP_BREAK": 2.0},
        "liq_strict": {"MIN_AMOUNT": 1e18},
        "cluster_relax": {"CLUSTER_MAX": 0.5, "CLUSTER_LOOKBACK": 120},
        "cluster_strict": {"CLUSTER_MAX": 0.000001},
        "minbars_high": {"MIN_BARS": 5000},
        "no_chase_require": {"CROSS_CLOSE_ABOVE": 0},
    }
    for name, params in overrides.items():
        a = yw.evaluate(recs, params=params, context=ctx)
        gold["overrides"][name] = {"params": params, "expect": scrub(a)}

    # 3) 合成用例：精确触发 cross / pullback / resurge / gain 分支
    def mk(c, dt, v=1000.0):
        return {"dt": dt, "open": c - 0.02, "high": c + 0.05,
                "low": c - 0.05, "close": c, "volume": v, "amount": c * v}

    d0 = date(2025, 1, 1)

    synthetic = {}

    # 3a) MA5 上穿 MA250（cross + cross_aux 均 True）
    bars = [mk(10.0, (d0 + timedelta(days=i)).isoformat()) for i in range(300)]
    base = date(2025, 11, 1)
    for j, c in enumerate([9.0, 9.1, 9.3, 9.6, 15.0]):
        bars.append(mk(c, (base + timedelta(days=j)).isoformat(),
                       1500 if j == 4 else 900))
    sctx = {"symbol": "CROSS", "name": "上穿"}
    synthetic["cross_up"] = {
        "bars": bars, "params": {}, "context": sctx,
        "expect": yw.evaluate(bars, params=None, context=sctx),
    }

    # 3b) 回踩确认 + 再放量上涨（pullback.ok + resurge.ok）
    bars = [mk(10.0, (d0 + timedelta(days=i)).isoformat()) for i in range(305)]
    bars.append(mk(20.0, "2025-11-02", 1500))     # 上穿日
    bars.append(mk(10.2, "2025-11-03", 900))      # 回踩触及
    bars.append(mk(10.3, "2025-11-04", 880))
    bars.append(mk(10.4, "2025-11-05", 860))
    bars.append(mk(10.6, "2025-11-06", 2000))     # 再放量上涨
    sctx = {"symbol": "PB", "name": "回踩"}
    synthetic["pullback_resurge"] = {
        "bars": bars, "params": {}, "context": sctx,
        "expect": yw.evaluate(bars, params=None, context=sctx),
    }

    # 3c) 历史涨幅分支 gain（LOOKBACK>750，idx-750 有底仓）
    bars = [mk(5.0 + i * 0.004, (d0 + timedelta(days=i)).isoformat())
            for i in range(800)]
    bars.append(mk(30.0, "2027-03-20", 1200))     # 末端暴涨 → gain 很大
    sctx = {"symbol": "GAIN", "name": "暴涨"}
    synthetic["gain_large"] = {
        "bars": bars, "params": {"LOOKBACK": 900}, "context": sctx,
        "expect": yw.evaluate(bars, params={"LOOKBACK": 900}, context=sctx),
    }
    synthetic["gain_ok"] = {
        "bars": bars, "params": {"LOOKBACK": 900, "MAX_GAIN_3Y": 100.0}, "context": sctx,
        "expect": yw.evaluate(bars, params={"LOOKBACK": 900, "MAX_GAIN_3Y": 100.0},
                              context=sctx),
    }

    # 3d) context 注入 price / mkt_cap（软偏好分支）
    bars = to_records(src["bars"][base_sym])
    sctx = {"symbol": base_sym, "name": base_sym[:6], "price": 99.0, "mkt_cap": 9e10}
    synthetic["context_cap"] = {
        "bars": bars, "params": {}, "context": sctx,
        "expect": yw.evaluate(bars, params=None, context=sctx),
    }
    sctx = {"symbol": base_sym, "name": base_sym[:6], "price": 3.0, "mkt_cap": 1e9}
    synthetic["context_cap_ok"] = {
        "bars": bars, "params": {}, "context": sctx,
        "expect": yw.evaluate(bars, params=None, context=sctx),
    }
    gold["synthetic"] = synthetic

    # 4) 数据不足（合成短序列）
    short = [{"dt": f"2026-01-{i+1:02d}", "open": 10.0, "high": 10.2,
              "low": 9.8, "close": 10.1, "volume": 1000.0, "amount": 1e7}
             for i in range(30)]
    sctx = {"symbol": "SHORT", "name": "短序列"}
    gold["insufficient"] = {
        "bars": short, "params": {}, "context": sctx,
        "expect": yw.evaluate(short, params=None, context=sctx),
    }

    OUT.parent.mkdir(parents=True, exist_ok=True)
    json.dump(gold, open(OUT, "w"), ensure_ascii=False, separators=(",", ":"))

    # 分支覆盖统计
    print("=== 真实股票 ===")
    for sym, c in gold["cases"].items():
        e = c["expect"]
        ck = e.get("checks", {})
        print(f"  {sym}: verdict={e['verdict']} stage={e['stage']} "
              f"平={ck.get('平',{}).get('ok')} 粘={ck.get('粘',{}).get('ok')} "
              f"翘={ck.get('翘',{}).get('ok')} 穿={ck.get('穿',{}).get('ok')} "
              f"踩={ck.get('踩',{}).get('ok')} 涨={ck.get('涨',{}).get('ok')} "
              f"止损={ck.get('止损',{}).get('triggered')}")
    print("=== 参数覆盖 ===")
    for name, c in gold["overrides"].items():
        e = c["expect"]
        ck = e.get("checks", {})
        reason = e.get("verdict_reason", "")
        print(f"  {name}: verdict={e['verdict']} stage={e['stage']} "
              f"平={ck.get('平',{}).get('ok')} 穿={ck.get('穿',{}).get('ok')} "
              f"穿aux={ck.get('穿',{}).get('cross_aux')} "
              f"粘={ck.get('粘',{}).get('ok')} 止损={ck.get('止损',{}).get('triggered')} "
              f"筛选={ck.get('筛选',{}).get('ok')} reason={reason[:24]}")
    print("=== 合成用例 ===")
    for name, c in gold["synthetic"].items():
        e = c["expect"]
        ck = e.get("checks", {})
        flt = ck.get("筛选", {})
        print(f"  {name}: verdict={e['verdict']} stage={e['stage']} "
              f"cross={ck.get('穿',{}).get('cross')} aux={ck.get('穿',{}).get('cross_aux')} "
              f"踩={ck.get('踩',{}).get('ok')} 涨={ck.get('涨',{}).get('ok')} "
              f"gain={flt.get('gain')} price={flt.get('price')} cap={flt.get('mkt_cap')}")
    print("=== 数据不足 ===")
    print(" ", gold["insufficient"]["expect"].get("verdict"),
          gold["insufficient"]["expect"].get("verdict_reason"))
    print(f"\n写入 {OUT} ({OUT.stat().st_size} bytes)")


if __name__ == "__main__":
    main()

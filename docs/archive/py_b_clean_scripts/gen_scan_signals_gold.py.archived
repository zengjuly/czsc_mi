"""生成 scan_signals 扫描信号分类金标（W255 / scan_market 阶段4第2批）。

从真实样例出发 + 合成覆盖各分支，用 Python 生产模块
mystery.core.scan_signals 的 classify / _three_resonance_of / filter_by_signal
产出金标，Rust 侧 mystery_core::scan_signals 逐字段对拍。

输出：rust/crates/mystery-core/tests/fixtures/scan_signals_gold.json
"""
import json
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
sys.path.insert(0, str(ROOT))

from mystery.core import scan_signals as ss  # noqa: E402

OUT = ROOT / "rust/crates/mystery-core/tests/fixtures/scan_signals_gold.json"


def base(**kw):
    d = {
        "price": 20.0, "high_120": 25.0,
        "true_resonance": False,
        "mystery": {
            "vap_atr": {}, "platform": {}, "signal": {}, "stage": {}, "resonance": {},
        },
        "yearline_wave": {},
    }
    d.update(kw)
    return d


cases = {}

# 1) 全默认（无换手 → chip_low_unknown）
cases["default_unknown"] = base()

# 2) VAP-ATR 突破 + 标签
cases["vap_break"] = base(mystery={
    "vap_atr": {"突破信号": True}, "platform": {}, "signal": {}, "stage": {}, "resonance": {},
})

# 3) 平台低位 + 缩量 → chip_low（含平台状态句）
cases["chip_low_platform"] = base(turnover_20=1.5, mystery={
    "vap_atr": {}, "platform": {"平台状态": "买横机会"}, "signal": {}, "stage": {}, "resonance": {},
})

# 4) 缩量但高位（回撤 <15%）→ chip_quiet
cases["chip_quiet"] = base(price=24.0, high_120=25.0, turnover_20=1.2, mystery={
    "vap_atr": {}, "platform": {"平台状态": "未突破"}, "signal": {}, "stage": {}, "resonance": {},
})

# 5) 缩量 + 回撤门 ≥15% → chip_low（价格回撤门）
cases["chip_low_retrace"] = base(price=20.0, high_120=25.0, turnover_20=1.8, mystery={
    "vap_atr": {}, "platform": {}, "signal": {}, "stage": {}, "resonance": {},
})

# 6) 换手 ≥2% → 无 chip_low / chip_quiet
cases["turnover_high"] = base(turnover_20=2.5, mystery={
    "vap_atr": {}, "platform": {"平台状态": "买横机会"}, "signal": {}, "stage": {}, "resonance": {},
})

# 7) turnover 顶层缺失 → mystery.turnover_20 路径
cases["turnover_from_mystery"] = base(mystery={
    "vap_atr": {}, "platform": {}, "signal": {}, "stage": {}, "resonance": {}, "turnover_20": 1.4,
})

# 8) turnover → vap_atr.自适应周期.avg_turnover 路径
cases["turnover_from_cycle"] = base(mystery={
    "vap_atr": {"自适应周期": {"avg_turnover": 1.3}}, "platform": {}, "signal": {},
    "stage": {}, "resonance": {},
})

# 9) 真三振 + 各形态信号
cases["patterns_and_resonance"] = base(true_resonance=True, mystery={
    "vap_atr": {}, "platform": {},
    "signal": {"强势反包阳": True, "向上跳空": True, "缺口类型": "突破", "低位地量": True},
    "stage": {}, "resonance": {},
})

# 10) 缺口三类：持续 / 衰竭
cases["gap_continuation"] = base(mystery={
    "vap_atr": {}, "platform": {}, "signal": {"缺口类型": "持续"}, "stage": {}, "resonance": {},
})
cases["gap_exhaustion"] = base(mystery={
    "vap_atr": {}, "platform": {}, "signal": {"缺口类型": "衰竭"}, "stage": {}, "resonance": {},
})

# 11) 阶段 + 突破质量
cases["stage_confirm"] = base(mystery={
    "vap_atr": {}, "platform": {}, "signal": {},
    "stage": {"stage": "拉升", "stage_name": "主升段", "breakout": {"quality": "回踩确认", "has_breakout": True}},
    "resonance": {},
})
cases["stage_false_breakout"] = base(mystery={
    "vap_atr": {}, "platform": {}, "signal": {},
    "stage": {"stage": "派发", "breakout": {"quality": "假突破", "has_breakout": True}},
    "resonance": {},
})

# 12) 250 日线主升浪候选
cases["yearline_candidate"] = base(yearline_wave={"verdict": "候选"})

# 13) price_pos 数据缺失
cases["no_price"] = base(price=None, high_120=25.0, turnover_20=1.4)

out = {"cases": {}}
for name, d in cases.items():
    out["cases"][name] = {"input": d, "expect_classify": ss.classify(d)}

# filter_by_signal / _three_resonance_of 用一组结果做过滤对拍
results = [
    dict(base(), __name__="r0"),
    dict(base(true_resonance=True), __name__="r1"),
    dict(base(mystery={"vap_atr": {"突破信号": True}, "platform": {}, "signal": {},
                        "stage": {}, "resonance": {"三级共振": True}}), __name__="r2"),
    dict(base(yearline_wave={"verdict": "候选"}), __name__="r3"),
    dict(base(mystery={"vap_atr": {}, "platform": {}, "signal": {"强势反包阳": True},
                        "stage": {}, "resonance": {}}), __name__="r4"),
]
# 存 classify 前的干净输入（Rust 侧自行 classify 打平）
filter_inputs = [
    {"name": r["__name__"], "input": {k: v for k, v in r.items() if k != "__name__"}}
    for r in results
]
# 先给每条补 classify 打平字段（真实扫描流程 d.update(classify(d))）
for r in results:
    r.update(ss.classify(r))

signals = ["vap_atr", "chip_low", "true_resonance", "three_resonance", "bull_engulf",
           "gap", "low_ground_volume", "yearline_candidate", "unknown_signal"]
out["filter"] = {s: [r.get("__name__") for r in ss.filter_by_signal(results, s)] for s in signals}
out["resonance"] = {r["__name__"]: ss._three_resonance_of(r) for r in results}
# 存 classify 前的原始 results，Rust 侧先 classify 打平再过滤，模拟真实扫描流程
out["filter_results"] = filter_inputs

OUT.write_text(json.dumps(out, ensure_ascii=False, indent=2), encoding="utf-8")
print(f"wrote {OUT} cases={len(cases)} signals={len(signals)}")

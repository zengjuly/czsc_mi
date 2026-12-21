#!/usr/bin/env python3
# -*- coding: utf-8 -*-
"""W590 验证：年线滤网 7 项扣分比例（0-1）生效 + 默认全 1 零 diff。"""
import sys, os
sys.path.insert(0, "/home/ubuntu/czsc_rust_dev")
import pandas as pd
from mystery.core.mystery_rules import MysteryLogic

# 构造有真实波动的序列，使 7 项扣分都非零（便于验证比例）
n = 300
close = [10.0 + 3.0 * (i % 17) / 17.0 + 0.5 * ((i * 7) % 11) / 11.0 for i in range(n)]
df = pd.DataFrame({
    "收盘价": close,
    "MA5":  [sum(close[max(0,i-4):i+1])/len(close[max(0,i-4):i+1]) for i in range(n)],
    "MA10": [sum(close[max(0,i-9):i+1])/len(close[max(0,i-9):i+1]) for i in range(n)],
    "MA20": [sum(close[max(0,i-19):i+1])/len(close[max(0,i-19):i+1]) for i in range(n)],
    "MA60": [sum(close[max(0,i-59):i+1])/len(close[max(0,i-59):i+1]) for i in range(n)],
    "MA250":[sum(close[max(0,i-249):i+1])/len(close[max(0,i-249):i+1]) for i in range(n)],
})

fn = MysteryLogic._yearline_distance_deduction
base = {"mode": "distance", "per_pct": 1.0, "cap": 0.0, "ma_period": 250}

# 断言1：默认全 1（不传 w 键）→ 与旧算法一致
d0, det0 = fn(df, dict(base))
print("[1] 默认全1 扣分 =", d0, "明细项数 =", len(det0))
assert d0 > 0, "默认扣分应 > 0（序列有波动）"

# 断言2：显式全 1 → 与断言1 完全一致（零 diff）
cfg_all1 = dict(base)
for k in ["w_close_base","w_close_ma60","w_ma5_base","w_ma10_base","w_ma20_base","w_ma60_base","w_bull"]:
    cfg_all1[k] = 1.0
d1, det1 = fn(df, cfg_all1)
print("[2] 显式全1 扣分 =", d1)
assert d1 == d0 and det1 == det0, "显式全1 应与不传权重完全一致"

# 断言3：全部权重 0 → 扣分 0
cfg0 = dict(base)
for k in ["w_close_base","w_close_ma60","w_ma5_base","w_ma10_base","w_ma20_base","w_ma60_base","w_bull"]:
    cfg0[k] = 0.0
dz, detz = fn(df, cfg0)
print("[3] 全0 扣分 =", dz)
assert dz == 0.0, "全0 应不扣分"

# 断言4：单项权重 0.5（收盘价/基准均线）→ 该项扣分减半，总扣分下降
cfg_half = dict(base); cfg_half["w_close_base"] = 0.5
dh, deth = fn(df, cfg_half)
print("[4] w_close_base=0.5 扣分 =", dh, "(默认", d0, ")")
assert 0 < dh < d0, "减半后总扣分应介于 0 和默认之间"
assert any("比例0.50" in x and "收盘价/基准均线" in x for x in deth), "明细应含比例0.50标记"

# 断言5：单项权重 0（MA60/基准）→ 该项明细扣分 0
cfg_off1 = dict(base); cfg_off1["w_ma60_base"] = 0.0
do, deto = fn(df, cfg_off1)
ma60_item = [x for x in deto if x.startswith("MA60/基准")]
print("[5] w_ma60_base=0 明细项 =", ma60_item)
assert ma60_item and "扣0.0分" in ma60_item[0], "MA60/基准 项应扣0分"

# 断言6：runtime_settings.yearline_filter_cfg 输出 7 个短键，默认全 1
from mystery.services.runtime_settings import yearline_filter_cfg
cfg = yearline_filter_cfg()
keys = ["w_close_base","w_close_ma60","w_ma5_base","w_ma10_base","w_ma20_base","w_ma60_base","w_bull"]
missing = [k for k in keys if k not in cfg]
print("[6] yearline_filter_cfg 权重键 =", {k: cfg.get(k) for k in keys})
assert not missing, f"缺少权重键: {missing}"
assert all(cfg[k] == 1.0 for k in keys), "默认应全 1"

# 断言7：cache tag 随权重变化
from mystery.services.analyze import yearline_filter_cache_tag
t_before = yearline_filter_cache_tag()
os.environ["MYSTERY_YLFILTER_W_BULL"] = "0.3"
# 重新导入以刷新模块级缓存（runtime_settings 有模块级 YLFILTER_OVERRIDE_PATH 但 cfg 每次读 env）
t_after = yearline_filter_cache_tag()
print("[7] cache tag 变化:", t_before != t_after)
assert t_before != t_after, "权重变化应改变 cache tag，触发重算"
del os.environ["MYSTERY_YLFILTER_W_BULL"]

print("\n✅ W590 Python 侧全部断言通过")

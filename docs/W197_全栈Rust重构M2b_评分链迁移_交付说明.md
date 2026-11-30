# W197 交付说明：czsc_mi 全栈 Rust 重构 M2b（评分链迁移 + 终态对拍）

> 执行时间：2026-11-28 · 分支：`rust_main`（基线 M2a @ a8a9649）
> 开发主阵地：**O3 隔离工作区** `/home/ubuntu/czsc_rust_dev`（仍不在 O2 开发，不影响 O3 现有 Streamlit Web）
> 最终 Web 部署目标：O2（本轮为计算核心迁移，尚未切流）

## 一、目标与结果

在 M2a 指标层（45 列逐字节对齐）基础上，把 **评分链**迁到 Rust `mystery-core::scoring`，并以金标终态为准逐字段对拍。

- **结果：3 只股全部字段对齐 Python 真实评分链**，终态综合评分 `0 / 49 / 0` 与 `gold_*.json` 完全一致。
- 覆盖：年线滤网（7 项 check）、资金腿、大盘腿（趋势/位置/涨幅/强度）、周线锚定、破五反五、主升浪信号、四维共振（含六门闩/真三振）、综合评分合成。
- 全 workspace 编译测试通过；从 O3 提交并推送 GitHub：commit `bf200d1`（`a8a9649..bf200d1`）。

## 二、金标样本覆盖（关键）

| 股票 | 年线滤网 | 共振评分 | 主升浪 | 综合评分 | 共振级别 | 说明 |
|---|---|---|---|---|---|---|
| sh600519 | ❌ | 0 | ❌ | **0** | 无共振 | 年线否决路径 |
| sz000001 | ✅ | 55 | ✅ | **49** | 一级共振 | 55×0.6 + 40×0.4 = 49，完整评分路径 |
| sh600150 | ❌ | 0 | ❌ | **0** | 无共振 | 年线否决路径 |

两类路径都覆盖：否决路径验证"年线一票否决恒 0"，完整路径验证评分公式与共振级别。

## 三、实现内容

```
rust/crates/mystery-core/
  src/scoring.rs            # 评分链：basic_filter_checks/analyze_capital_flow/
                            #   analyze_market_trend/weekly_anchor_check/check_po5_fan5/
                            #   main_bull_wave_signal/calculate_resonance_score/evaluate
  src/indicators.rs         # 新增 rolling_mean_pub（大盘/周线 MA 复用 M2a 精确 Kahan 算法）
  tests/score_gold.rs       # 评分链对拍（3 股 × 全字段）
  tests/fixtures/score_*.json × 3   # 离线基准（真实 Python 函数生成，输入自包含）
```

### 关键口径（已逐项对齐）

- **年线滤网**：收盘价≥MA250 且 ≥MA60、均线多头排列、各均线>MA250；一票否决 → 综合评分恒 0、真三振恒 False。
- **资金腿**：量比=当日量/(前5日均量+1e-8)，score≥8 或 量比≥1.5 判活跃；量比≥1.8 +12、≥1.5 +8、成交额放大 +5、换手≥3% +3，上限 20。
- **大盘腿**：收盘 vs MA20/MA60 判趋势；近120日分位判 position（≥0.85 高位 / ≤0.15 低位）；默认 W71 口径。
- **主升浪**：年线滤网 AND 周线锚定(收盘>60周线且斜率≥0) AND (价>MA5 或 破五反五)。
- **四维共振**：个股严格腿(基础过滤 AND(均线多头 OR 价>MA20)) +30、大盘向上 +25、行业向上 +25、资金分 ≤20；大盘高位 −15；真三振 = 六门闩全 true。
- **综合评分**：`共振评分×0.6 + (40 if 主升浪 else 0)×0.4`，round 到 1 位。

## 四、验证记录（O3 隔离，低优先级）

```
source ~/.cargo/env && cd /home/ubuntu/czsc_rust_dev/rust
export CARGO_NET_OFFLINE=true CARGO_BUILD_JOBS=2
nice -n 19 cargo test --workspace --release
# core 3 单测 + indicators_gold + score_gold 全 ok；server/web 编译 ok
```

- 编译全程 `nice -n 19` + 2 jobs，不抢占资源；O3 现有 Streamlit Web 仍 HTTPS 200，未停服。
- 基准由本地调用真实 `MysteryLogic`/`resonance`/`scorer` 函数离线生成（不改公式）。

## 五、提交

| commit | 内容 |
|---|---|
| `bf200d1` | M2b：评分链迁移 + 终态对拍（7 files, +460） |

已推送 `git@github.com:zengjuly/czsc_mi.git` 的 `rust_main`。本地/O3/远端三处 HEAD 均为 `bf200d1`，工作区干净。

## 六、后续（M2c / M3）

- **M2c**：迁剩余展示型规则（main_wave 状态、checklist8 主升浪8项、platform 平台突破、VAP-ATR、patterns 形态、stage 阶段、technical 快照）——这些不进评分，可分批迁移并对拍 JSON 快照。
- **M3**：迁 services（扫描/同步/日报）+ Web 全功能，Web 在 O2 部署切流，下线 Streamlit。

## 七、常用命令

```bash
cd /home/ubuntu/czsc_rust_dev && source ~/.cargo/env
cd rust && export CARGO_NET_OFFLINE=true CARGO_BUILD_JOBS=2
nice -n 19 cargo test --workspace --release
nice -n 19 cargo test -p mystery-core --release --test score_gold
cd /home/ubuntu/czsc_rust_dev && git add -A && git commit -m "..." && git push origin rust_main
```

> 注：本地沙箱无法直连 GitHub 443，所有推送统一在 O3 用其 deploy key 完成；本地仅作开发/诊断与文档，通过 O3 bundle 同步。

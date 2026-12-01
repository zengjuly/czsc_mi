# W248 · scan_market 阶段3（第4批）：mystery_rules 主升浪展示规则原生化 —— 自测交付

> 时间：2026-12-01 · 范围：`mystery/core/mystery_rules.py` 主升浪展示规则（最后一块未迁移的展示规则）
> 铁规遵循：功能与原版全对齐 / 自己测完备 / 更新设计文档 / 金标逐字段 diff=0

## 一、结论（先看这里）

| 项 | 结果 |
|---|---|
| 迁移对象 | `main_bull_wave_analysis`（主升浪状态）+ `main_bull_wave_checklist`（主升浪 8 项） |
| Rust 模块 | `mystery-core/src/main_wave.rs`（新增，纯计算零 IO），注册到 `lib.rs` |
| 金标对拍 | 真实 3 股 + 2 合成 + 数据不足，逐字段 **diff=0**（3/3 测试） |
| 全套回归 | workspace 全绿（见第七节） |
| 运行时行为 | 本轮仅 core 新增模块未接 handler，binary 行为不变；阶段3 剩余 service 外壳 |

## 二、迁移范围与边界

`mystery_rules.py`（918 行）共 14 个方法。此前已迁移/覆盖情况：

| 方法 | 覆盖状态 |
|---|---|
| `_basic_filter_checks` / `basic_filter` / `basic_filter_checks` | ✅ `scoring.rs::basic_filter_checks`（M2b） |
| `three_resonance_analysis` | ✅ `scoring.rs::calculate_resonance_score`（M2b/W241，四维评分+六门闩） |
| `weekly_anchor_check` | ✅ `scoring.rs::weekly_anchor_check` |
| `check_po5_fan5` | ✅ `scoring.rs::check_po5_fan5` |
| `main_bull_wave_signal` | ✅ `scoring.rs::main_bull_wave_signal` |
| `comprehensive_signal_analysis` | ✅ `scoring.rs::evaluate_with_options`（信号链） |
| **`main_bull_wave_analysis`** | 🆕 本批 `main_wave.rs` |
| **`main_bull_wave_checklist`** | 🆕 本批 `main_wave.rs` |
| `platform_breakthrough_analysis` | ⏳ 依赖完整周期 DataFrame（周/月箱体），属 service 外壳阶段 |
| `_analyze_cycle_box` | ⏳ 同上 |
| `technical_detail_capture`（筹码） | ⏳ 已由 `display.rs::analyze_stage` 覆盖筹码峰逻辑，方法壳待接 |

> 本批聚焦两个**输入为指标序列、可纯函数化**的展示规则；依赖多周期 DataFrame 的平台/箱体方法留在 service 外壳阶段一并接入。

## 三、实现内容

### `main_bull_wave_analysis`（主升浪状态）

四态判定：`主升持股期` / `空中加油` / `强势上升` / `观望`。
- MA5 斜率 = `(tail(5).dropna 末 - 首)/4`，分 `>0.5 / >0 / <=0` 三档文本；
- 持股期：近 5 日 ≥3 日收盘 > MA5；
- 空中加油：近 20 日振幅 <15% 且量比 <1；
- `判定依据` 首位插入 `判定结果: {状态}`。

### `main_bull_wave_checklist`（主升浪 8 项）

8 个布尔项 + 平台范围 + 详情 + 满足数量/占比 + 综合判断（高/中概率/关注/暂不参与）：
1. 60 日振幅 <25%（长期横盘）
2. MA60 近 5 日上行
3. 收盘价突破近 20 日箱体上沿（含平台范围上沿/下沿/周期）
4. 当日量 / 20 日均量 ≥2
5. 回踩不破平台支撑 + MACD 零轴金叉
6. RSI >50 且上行（缺数显式标注，不按 0 处理）
7. 近 3 日 ≥2 日上涨（主力资金连续流入）
8. 行业板块同步走强（industry_trend 三态）

## 四、附带修复：candlestick 无符号减法下溢（真实 bug）

全套 workspace **debug 模式**测试暴露 `candlestick.rs` 一处 panic：
`candlestick_gold_synthetic_all_detectors` 在 `p_diedie_duofangpao` 的
`bs[i - n_bars + 1..=i]` 处 `attempt to subtract with overflow`。
根因是 Rust 减法左结合——`i - n_bars + 1` 实为 `(i - n_bars) + 1`，
当 `i == n_bars-1` 时 `i - n_bars` 下溢（此前 release 构建不做溢出检查故未暴露）。
同类模式共 3 处，一并改为先加后减 `(i + 1) - n_bars`：
`ma()`、`avg_body()`、`p_diedie_duofangpao()`。修复后 candlestick_gold 2/2 恢复。

## 五、对拍口径（两个关键攻坚）

1. **Python `round()` half-even**：用 `format!("{:.*}").parse()` 实现 correctly-rounded 银行家舍入，平台范围 `round(x,2)` 与 Python 逐位对齐（非 Rust 的 `.round()` 四舍五入）。
2. **pandas skipna 语义**：`max/min/mean` 一律跳 NaN；`tail(n).dropna()` 取末尾 n 项再丢 NaN；RSI 倒数第 6 项用原始序列（不 dropna），NaN 时显式走「RSI缺失」分支，不静默当 0。
3. **f-string 数值文本**：`{:.2f}`/`{:.1f}` → Rust `{:.2}`/`{:.1}`，同一舍入规则；详情/判定依据文本逐字复刻（含 emoji、`>=`/`<=`、中文括号）。

## 六、金标与自测

- 金标脚本 `scripts/gen_main_wave_gold.py`：从 `w241_gold.json` 真实 3 股日 K → `indicators.enrich_indicators` → `MysteryLogic` 两方法，产出期望 JSON；含合成「上涨突破」「下跌缩量」覆盖分支，以及数据不足用例。
- 金标文件 `tests/fixtures/main_wave_gold.json`（1.05 MB）。
- 对拍：`tests/main_wave_gold.rs` 递归逐字段比较（浮点 1e-6 容差，键集合严格一致），**3/3 全绿**。

## 七、验证记录

| 项 | 结果 |
|---|---|
| `cargo test -p mystery-core --test main_wave_gold` | 3 passed / 0 failed |
| `cargo test --workspace` | **77 项全绿 / 0 失败**（较 W247 的 72 项 +5：main_wave 金标 3 + lib 单测 2） |
| candlestick 下溢修复验证 | `cargo test -p mystery-core --test candlestick_gold --lib` → 2/2 + 22/22 全绿 |
| O3 aarch64 对拍 | `cargo test -p mystery-core --test main_wave_gold` → 3/3 全绿 |
| CI | run `46616549891`（远端 main `147eec6`）13 步骤全 success（Test core / Build server / Build web wasm / Package） |
| 运行时影响 | 无（binary 行为不变，服务不重启） |

## 八、后续（阶段3 收尾）

- 阶段3 剩余：`platform_breakthrough_analysis` + `_analyze_cycle_box`（多周期箱体，依赖完整 DataFrame）→ 与 service 外壳阶段合并处理；
- 再下一步：payload 编排（40+ 字段）→ scan 编排（去 Python CLI fork）→ 彻底原生收官。

## 九、常用命令

```bash
cd /tmp/czsc_rust && python3 scripts/gen_main_wave_gold.py
cd rust && cargo test -p mystery-core --test main_wave_gold
cd rust && cargo test --workspace
```

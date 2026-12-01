# W250 · scan_market 阶段3收尾：平台突破 + 多周期箱体原生化 —— 自测交付

> 日期：2026-12-01
> 性质：全量迁移 Rust 重构，scan_market 计算内核「阶段3」最后一批（第5批）。
> 口径：逐字对齐 Python 生产 `mystery/core/mystery_rules.py`，纯计算零 IO，金标逐字段 diff=0。

---

## 1. 背景与定位

全量迁移的唯一剩余计算内核是 `scan_market`（`analyze_one_stock` 评分+展示链）。此前分阶段推进：

| 阶段 | 内容 | 状态 |
|---|---|---|
| 阶段1 (W241) | 放量突破大盘腿 + 金标基线 + 评分编排入口 | ✅ |
| 阶段2 (W243) | 资金腿口径澄清 + native_analyze 评分骨架 | ✅ |
| 阶段3-1 (W244) | candlestick 14 检测器 | ✅ |
| 阶段3-2 (W245) | wave3 三浪主升 10 纯函数 | ✅ |
| 阶段3-3 (W246) | yearline_wave 250 日线主升浪 | ✅ |
| 阶段3-4 (W248) | mystery_rules 主升浪展示规则 | ✅ |
| **阶段3-5 (W250，本批)** | **platform_breakthrough + _analyze_cycle_box 平台突破/多周期箱体** | ✅ |

W248 设计文档明确登记「阶段3 剩余 `platform_breakthrough_analysis`/`_analyze_cycle_box`（多周期箱体，随 service 外壳阶段处理）」。本批即补齐这块，**阶段3 纯计算模块至此全部原生化**。

## 2. 移植内容

新增 Rust 模块 `rust/crates/mystery-core/src/platform_breakthrough.rs`（纯计算零 IO，零新增依赖），`lib.rs` 注册：

| Python 源函数 | Rust 对应 | 说明 |
|---|---|---|
| `MysteryLogic._analyze_cycle_box` | `analyze_cycle_box(...)` | 周/月箱体：上沿/下沿/当前价/位置(5态)/状态(5态)/距上下沿/自适应周期/详情 |
| `MysteryLogic.platform_breakthrough_analysis` | `platform_breakthrough_analysis(...)` | 主入口：自适应 VAP-ATR 平台 + 周/月箱体 + 固定 20 日箱体 + 突破/买横信号 |

自适应 VAP-ATR 平台直接复用 `display::analyze_platform`（W 早期已与 Python `analyze_adaptive_platform` 逐字段对拍），本模块负责把其结果组装成 Python dict 结构（含详情文本、平台范围、自适应周期）。

### 对齐要点（易错点）

- **嵌套 Option**：`Vec<Option<f64>>::last().copied()` 产生 `Option<Option<f64>>`，须 `.flatten()`（debug 编译暴露，release 不查）。
- **round half-even**：Python `round()` 用 `format!("{:.*}").parse()` 实现 correctly-rounded half-even。
- **pandas skipna**：`max/min/mean` 跳 NaN，`tail(n)` 取末尾 n 项；`iloc[-1]` 取最后一根。
- **f-string 文本**：`{:.2f}/{:.1f}` → `format!("{:.2}")/"{:.1}"`；float 默认 str（如 `POC=3.0`）用 `py_float_str` 补 `.0`。
- **涨跌停幅度**：300/301/688 开头 20%，其余 10%（复用 display.rs 口径）。
- **箱体位置阈值**：tolerance=0.02；上沿上方/上沿附近/箱体内/下沿附近/下沿下方 5 态判定顺序逐字复刻。

## 3. 金标与对拍

- 生成脚本 `scripts/gen_platform_breakthrough_gold.py`：从 `w241_gold.json` 真实 3 股日K（1200 根）出发，复用生产 `indicators.enrich_indicators` 产出 MA20/MACD/MACD_Signal/量比/MACD_信号；周/月线用 `resample("W-FRI"/"ME")` 派生（与 `analyze.py::resample_bars` 同口径）。
- 用例：真实 3 股（含周/月箱体）+ 真实股无周期 + 合成横盘买横 + 合成放量突破 + 数据不足 30 日。
- 金标文件：`rust/crates/mystery-core/tests/fixtures/platform_breakthrough_gold.json`（1.15 MB）。
- 对拍测试 `tests/platform_breakthrough_gold.rs`：递归逐字段比较（浮点 1e-6 容差、键集合严格一致）。

**对拍结果：`gold_real_and_synthetic` + `module_unit_cycle_box` 2/2 全绿，逐字段 diff=0。**

金标覆盖的各分支状态：

| 用例 | 平台状态 | 突破信号 | 买横信号 | 周/月箱体 |
|---|---|---|---|---|
| 600312.SH | 横盘整理 | False | False | 有 |
| 300436.SZ | 横盘整理 | False | False | 有 |
| 920839.BJ | 横盘整理 | False | False | 有 |
| 600312_nocycle | 横盘整理 | False | False | 无 |
| SYN_flat | 买横机会 | False | True | 有 |
| SYN_up_breakout | 横盘整理 | False | False | 有 |
| SYN_short | 未知 | False | False | 有 |

## 4. 自测汇总

- 新模块单测 + 金标对拍：2/2 全绿。
- `cargo check -p mystery-core`：通过。
- 全套 workspace 测试：**85 项全绿（0 失败）**（W249 的 79 + 本批 core 单测/对拍等）。
- **CI**：run `46638973989` 13 步骤全 success（Test core / Build server / Install trunk / Build web wasm / Package 全绿）。
- **O3 aarch64**：`cargo check -p mystery-core` EXIT=0；对拍 `platform_breakthrough_gold` 2/2 全绿。
- 本轮仅 core 新增模块并注册，未接 handler，运行时 binary 行为不变，O3 服务未重启（与 W244–W248 各批同策略）。

## 5. 剩余待办（阶段4+，不在本批）

阶段3 纯计算模块已全部原生化，但「彻底去 Python」仍需：

1. **service 外壳 / payload 全字段编排器**：Rust 版 `run_mystery` → `analyze_one_stock`（40+ 字段 payload），把已就绪的 core 模块接入 handler。
2. **数据层 amount 缺口**：`data.rs::daily_bars` 不含 amount（资金腿额比 +5 依赖），需新增含 amount 的读取方法（W243 已识别）。
3. **主扫描 CLI / sector_scan / rebuild**：仍跑 Python 编排层。

## 6. 产物

- Rust 模块：`rust/crates/mystery-core/src/platform_breakthrough.rs`
- 测试：`rust/crates/mystery-core/tests/platform_breakthrough_gold.rs`
- 金标：`rust/crates/mystery-core/tests/fixtures/platform_breakthrough_gold.json`
- 生成脚本：`scripts/gen_platform_breakthrough_gold.py`
- 本文档：`/workspace/W250_scan_market阶段3收尾_平台突破与多周期箱体原生化_自测交付.md`（同步 `docs/`）
- 设计文档：第 13 章登记 W250（同步 `docs/DESIGN_DOCUMENT.md`）

# W251 · scan_market 阶段4第1批：高信噪比形态检测原生化 —— 自测交付

> 日期：2026-12-01
> 性质：全量迁移 Rust 重构，payload 全字段编排器「阶段4」第1批（底层形态函数）。
> 口径：逐字对齐 Python 生产 `mystery/core/patterns_adv.py`，纯计算零 IO，金标逐字段 diff=0。

---

## 1. 背景与定位

阶段3 已把 scan_market 的**纯计算模块**全部原生化（W241–W250），但运行时仍走 Python 编排层。阶段4 目标是落地「Rust 版 `run_mystery` → `analyze_one_stock` 全字段编排器」（payload 40+ 字段），把已就绪的 core 模块接入。

经盘点，`run_mystery`（`pipeline.py::run_mystery`）串联 9 个 dict + `scorer.combine`，其中若干底层纯函数尚未迁移。按依赖顺序，**第一批**选依赖最少、纯 K 线、有明确生产调用点的 `patterns_adv` 三函数——它们被 `run_mystery` 直接挂入 `bd.signal`（强势反包阳/向上跳空/缺口类型/低位地量）与 `bd.patterns`（明细）。

## 2. 移植内容

新增 Rust 模块 `rust/crates/mystery-core/src/patterns_adv.rs`（纯计算零 IO、零新增依赖），`lib.rs` 注册：

| Python 源函数 | Rust 对应 | 功能 |
|---|---|---|
| `detect_bullish_engulfing` | `detect_bullish_engulfing(bars)` | 强势反包阳：昨阴今阳 + 吞没 + 放量(>1.5×) + 强势位置(低位/站上MA5) |
| `detect_gap` | `detect_gap(bars)` | 向上跳空缺口三类(突破/持续/衰竭) + 1%幅度闸门 + 三日不补确认 |
| `detect_low_ground_volume` | `detect_low_ground_volume(bars)` | 低位地量：回撤≥15% + 近20日地量 + MA20<MA60 长期缩量 |

配套：`Bar` 结构 + `bars_from_json`（直接吃裸 K 线 open/high/low/close/volume，无需 enrich_indicators）。

### 对齐要点（易错点）

- **round half-even**：Python `round()` 用 `format!("{:.*}").parse()`。
- **f-string float 默认 str**：`{GAP_MIN_PCT}` 输出 `1.0`（非 `1`），用 `py_float_str` 补 `.0`；`{:.2f}/{:.1f}` → `{:.2}/{:.1}`。
- **常量**：VOL_RATIO=1.5 / LOW_RETRACE=0.15 / CONSOLIDATION_RANGE=0.12 / RALLY_PCT=0.35 / EXHAUST_GAP_PCT=3.0 / GAP_MIN_PCT=1.0 / FILL_CONFIRM_DAYS=3 / GAP_EPS=1e-6。
- **缺口幅度闸门**：仅「最近一次」跳空达阈值才计入有效缺口，不向前回溯历史大缺口（W41 修复口径）。
- **三日不补**：缺口后 low 始终 > 缺口位（昨高）连续计数，≥3 日确认。

## 3. 金标与对拍

- 生成脚本 `scripts/gen_patterns_adv_gold.py`：从 `w241_gold.json` 真实 3 股日K（1200 根）+ 6 合成用例（强势反包阳 / 突破缺口 / 噪声缺口<1% / 低位地量 / 数据不足 2/3/50 根）产出期望。
- 金标文件：`rust/crates/mystery-core/tests/fixtures/patterns_adv_gold.json`（573 KB）。
- 对拍测试 `tests/patterns_adv_gold.rs`：递归逐字段比较（浮点 1e-6 容差、键集合严格一致），每例对拍三函数返回值。

**对拍结果：`gold_real_and_synthetic` 全绿，逐字段 diff=0。**

| 用例 | 反包阳 | 缺口类型 | 低位地量 |
|---|---|---|---|
| 600312.SH | False | 持续 | False |
| 300436.SZ | False | 持续 | False |
| 920839.BJ | False | 无 | False |
| SYN_engulf | True | 无 | False |
| SYN_gap_breakout | False | 突破 | False |
| SYN_gap_noise | False | 无（噪声过滤） | False |
| SYN_low_volume | False | 无 | True |
| SYN_short2/3/60 | False | 无 | False |

## 4. 自测汇总

- 新模块单测 + 金标对拍：全绿。
- `cargo check -p mystery-core`：通过。
- 全套 workspace 测试：**87 项全绿（0 失败）**。
- **CI**：run `46665289618` #42 build-and-test **succeeded in 8m41s**（1 warning，非失败）。
- **O3 aarch64**：`cargo check -p mystery-core` EXIT=0；对拍 `patterns_adv_gold` 1/1 全绿。远端 main `872c57d`。
- 本轮仅 core 新增模块并注册，未接 handler，运行时 binary 行为不变（与 W244–W250 各批同策略）。

## 5. 剩余待办（阶段4+，不在本批）

阶段4 payload 全字段编排器仍需迁移的纯计算函数（按依赖顺序）：

1. `resonance.py` 辅助（options 归一化 / yearline / index_lag / industry_trend / 共振诊断 gates）
2. `three_resonance_analysis` + `comprehensive_signal_analysis`（三振 + 综合信号）
3. `patterns.recognize_all_patterns`（头肩/双顶底/三角/楔形 4 检测器）
4. `build_technical_snapshot` + po5/anchor/chip 等 dict 版辅助
5. `stage._eval_breakout`（突破质量）
6. `scorer.combine`（三开关 + 建议/真三振）
7. 最终 `run_mystery` 全字段编排 + 数据层 amount 缺口 + 主扫描 CLI/sector_scan/rebuild 去 Python

## 6. 产物

- Rust 模块：`rust/crates/mystery-core/src/patterns_adv.rs`
- 测试：`rust/crates/mystery-core/tests/patterns_adv_gold.rs`
- 金标：`rust/crates/mystery-core/tests/fixtures/patterns_adv_gold.json`
- 生成脚本：`scripts/gen_patterns_adv_gold.py`
- 本文档：`/workspace/W251_scan_market阶段4第1批_高信噪比形态检测原生化_自测交付.md`（同步 `docs/`）
- 设计文档：第 13 章登记 W251（同步 `docs/DESIGN_DOCUMENT.md`）

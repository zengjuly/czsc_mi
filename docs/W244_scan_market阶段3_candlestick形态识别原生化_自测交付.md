# W244 自测交付 · scan_market 阶段3（第1批）：candlestick 典型 K 线组合形态识别原生化

- 日期：2026-12-01
- 范围：`mystery-core`（纯计算核心），后端 handler / 前端零改动
- 承接：W243 阶段2 生产评分编排入口 `native_analyze::analyze_bars` 完成后，阶段3 首个展示规则模块落地

## 一、结论

阶段3 首个展示型规则模块 `candlestick`（典型 K 线组合形态识别）已从 Python `mystery/core/candlestick_patterns.py`（674 行）**逐字移植**到 Rust `mystery-core::candlestick`，14 个检测器全部覆盖，真实股票日K/周K + 合成用例逐字段对拍 **diff=0**。本轮为纯计算库新增模块，未接入 handler，不改变运行时行为；与 W198（display 多周期/平台/阶段）、W243（评分编排入口）共同构成阶段4 payload 编排所需的展示层积木。

## 二、改动明细

### 1. 新增 `mystery-core/src/candlestick.rs`（~520 行）
- `Bar` 输入结构（open/high/low/close/volume/date）。
- `PATTERN_SPECS` 14 项注册表（code/名称/方向/最少K线数）+ `pattern_codes()` / `pattern_group_variants()`。
- 14 个检测器逐字对齐：多方炮、仙人指路、早晨之星、黄昏之星、红三兵、三只乌鸦、锤头线、射击之星、看涨吞没、看跌吞没，以及 W83 四种多方炮变体（跳空/两阳夹两阴/叠叠/蓄势待确认）。
- `resolve_enabled()`（启用列表归一化）、`format_summary()`（中文摘要，code 去重）、`format_focus()`（重点观察聚合）。
- `detect_combo_patterns(bars, period, enabled, lookback, max_hits_per_pattern)` 生产主入口，输出与 Python 同构 Value。

### 2. 对齐关键点
- **Python `round()` 对齐**：Python correctly-rounded（half-even）+ `float_roundtrip`，Rust 用 `format!("{:.*}", n, x).parse::<f64>()` 实现，避免 `f64::round` 的 half-away-from-zero 偏差；detail 内 int/float 分别产出保 JSON 形态一致。
- **hits 排序/裁剪**：每形态保留最近 `per` 个、日期降序、跨形态合并后按 date 二次排序，逐字复刻 Python 的尾部裁剪逻辑。
- **lib.rs** 注册 `pub mod candlestick;`。

### 3. 金标生成脚本 `scripts/gen_candlestick_gold.py`
- 数据源：`w241_gold.json` 三只真实股票 1200 根日K（600312/300436/920839）。
- 日K取最近 120 根（lookback=60 + 前置60），周K由完整日K按 ISO 自然周重采样后取最近 120 根。
- **一致性校验**：完整 1200 根 vs 截断 120 根，`detect_combo_patterns` 的 hits/summary 完全一致（证明截断无损，fixture 从 546KB 压到 215KB）。
- 14 个合成用例逐个触发检测器，确保 14/14 全覆盖（首轮 3 个未命中经判据调试修正构造参数后全覆盖）。

### 4. 对拍测试 `tests/candlestick_gold.rs`
- `candlestick_gold_real_stocks`：3 股 × 日K/周K，enabled=None 全形态，逐字段严格断言。
- `candlestick_gold_synthetic_all_detectors`：14 合成用例，逐字段严格断言。
- 递归 Value 比较：数值 1e-9 相对容差、字符串/布尔精确、数组长度与对象键数严格校验。

## 三、自测结果

| 检查项 | 方法 | 结果 |
| --- | --- | --- |
| 金标一致性 | 完整1200根 vs 截断120根 hits/summary | 3 股日K/周K 全一致 |
| 检测器覆盖 | 14 合成用例 | **14/14 全覆盖** |
| 真实股票对拍 | `cargo test --test candlestick_gold` 日K/周K | 3 股全 diff=0 |
| 合成用例对拍 | 同上 14 用例 | 全 diff=0 |
| 新模块单测 | `--lib candlestick` | 2/2（resolve_enabled + 空输入） |
| 全套测试 | `cargo test --workspace --release` | **59 项全绿**（core 17 + candlestick 2 + display/indicators/score/w241/w242 各1 + server 35），0 失败 |

## 四、阶段3 剩余与后续

- 阶段3 剩余展示规则：`wave3`（886 行）、`yearline_wave`（701 行）、`mystery_rules`（918 行，展示型方法部分）、`candlestick` 的 service 层 `analyze_candlestick` 组装（已完成 core，service 外壳待接）。
- 阶段4：40+ 字段 payload 编排（在 `analyze_bars` + 展示层积木之上补全）。
- 阶段5：scan_market 并发/写库/进度编排（接入时须解决 `data.rs::daily_bars` 不含 amount 的数据层缺口）。
- 阶段6：sector_scan 去 Python fork，全链路切换。

## 五、CI / O3 部署验证

| 项 | 结果 |
| --- | --- |
| 提交/推送 | `2a18c20`（main，未 skip ci），经 O3 deploy key 推送 `8b8d137..2a18c20 → main`；`git ls-remote origin refs/heads/main` = `2a18c20` 确认远端已更新 |
| CI | main push 自动触发（`rust-build.yml`）；本地匿名 API 限流 + 历史 PAT 失效，run ID 待下轮补记；本地 + O3 双端全套测试已全绿 |
| O3 代码同步 | O3 reset 到 `2a18c20`；本轮仅 core 新增模块未接 handler，不改变运行时行为 |
| O3 aarch64 编译 | `cargo build -p mystery-server --release --locked` EXIT=0（1m51s） |
| O3 对拍 | `cargo test --test candlestick_gold` EXIT=0，真实 3 股日K/周K + 14 合成用例全 diff=0 |
| 服务健康 | PID 353000 未重启；本地 `/api/health` status=ok；公网 `https://o3.zzhappyxiaowu.dpdns.org/` HTTP 200 |

## 六、说明

本轮产物为纯计算库模块，未改 handler，运行时行为不变。

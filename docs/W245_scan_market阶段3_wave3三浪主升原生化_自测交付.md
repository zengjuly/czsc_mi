# W245 自测交付 · scan_market 阶段3（第2批）：wave3 三浪主升策略原生化

- 日期：2026-12-01
- 范围：`mystery-core`（纯计算核心），后端 handler / 前端零改动
- 承接：W244 阶段3 第1批 candlestick 形态识别原生化完成后，阶段3 第2批展示规则落地

## 一、结论

阶段3 第2批 `wave3`（三浪主升策略）已从 Python `mystery/core/wave3.py`（886 行）**逐字移植**到 Rust `mystery-core::wave3`（870 行），10 个纯函数全部覆盖，真实股票日/周/月K + 合成分支用例 + 仓位边界 + 组合风险逐字段对拍 **diff=0**。本轮为纯计算库新增模块，未接 handler、不改变运行时行为。

## 二、改动明细

### 1. 新增 `mystery-core/src/wave3.rs`（870 行）
逐字移植 wave3.py 的 10 个函数：
- `assess_positions` / `period_position`：日/周/月三周期位置评估（趋势方向 + 价格分位 + 均线位置 + MA20 斜率），趋势允许三态判定。
- `detect_wave_structure`：第一浪上涨/第二浪回调/第三浪放量突破的分段极值算法（`min/max(range,key)` 取首次出现的 tie 行为逐字复刻）。
- `iron_rules`：九条铁律（第4/6条 soft 偏好、strict 升级硬项），硬/软分档与 rule_quality。
- `workflow`：十步流程状态机（含趋势衰竭第10步门闩）。
- `position_size`：整手仓位公式 + 无止损/除零/单票上限保护。
- `pearson` / `correlation_matrix` / `portfolio_risk`：组合总风险（相关矩阵合成 + 高相关缩放 + 非半正定截断）。
- `evaluate` / `evaluate_portfolio`：单票与组合层编排（三态 verdict：候选/观察/回避）。

### 2. 对齐要点
- **Python `round()` correctly-rounded half-even**：统一 `format!("{:.*}").parse()`；`rule_quality` 用 1 位小数（曾误用 2 位导致 33.33 vs 33.3，已修正）。
- **`min/max(range,key)` tie**：Rust 折叠仅在严格 `<`/`>` 时更新，复刻 Python 取首次出现。
- **组合风险 items 保序**：保持调用方插入顺序（Python dict 保序），`risk_by_symbol`/`high_corr_pairs` 顺序一致。
- **`note` 文本**：`total_risk_pct` 用 3 位小数（与 Python `out['total_risk_pct']` 同源），高相关/非半正定追加文案逐字对齐。

### 3. 金标生成脚本 `scripts/gen_wave3_gold.py`
- 数据源：`w241_gold.json` 真实日K（3 股 × 1200 根），pandas 按 W-FRI/ME 规则复刻生产 `resample` 派生周K/月K。
- 合成用例覆盖全分支：数据不足 / 第三浪放量突破候选（7/7 硬项全过）/ 无第一浪 / 二浪回撤过深不合格；仓位边界 5 例；pearson 3 例（完全相关/零方差/样本不足）。
- 组合层：3 只候选 + 高相关收益序列，覆盖 correlation_matrix + portfolio_risk + 高相关缩放。
- 首轮合成用例因不足 60 根被误判"数据不足"，经判据调试重构为「横盘60根 + W1 + W2 + W3」序列后全覆盖。

### 4. 对拍测试 `tests/wave3_gold.rs`
- 5 个测试：真实股票全字段 / 合成分支全字段 / 仓位边界 / pearson 边界 / 组合层。
- 递归 Value 比较：数值 1e-7 相对容差、字符串/布尔精确、数组长度与对象键数严格校验。

## 三、自测结果

| 检查项 | 方法 | 结果 |
| --- | --- | --- |
| 真实股票对拍 | 3 股日/周/月K evaluate 全字段 | diff=0 |
| 合成分支对拍 | 数据不足/突破候选/无W1/W2过深 + 位置/结构/铁律/流程/仓位 | diff=0 |
| 仓位边界 | 5 例（正常/无止损/资金非正/风险越界/单票上限截断） | 全 diff=0 |
| pearson 边界 | 3 例（完全相关/零方差/样本不足） | 全 diff=0 |
| 组合层对拍 | 3 候选 + 高相关 + correlation + portfolio + 缩放 | diff=0 |
| 新模块单测 | `--lib wave3` | 2/2 |
| 全套测试 | `cargo test --workspace --release` | **65 项全绿**（core 19 + wave3 5 + candlestick 2 + display/indicators/score/w241/w242 各1 + server 35），0 失败 |

## 四、CI / O3 部署验证

| 项 | 结果 |
| --- | --- |
| 提交/推送 | `e48a8a3`（main，未 skip ci），经 O3 deploy key 推送 `73a6874..e48a8a3 → main`；`git ls-remote origin refs/heads/main` = `e48a8a3` 确认远端已更新 |
| CI | main push 自动触发（`rust-build.yml`）；本地匿名 API 限流 + 历史 PAT 失效，run ID 待下轮补记；本地 + O3 双端全套测试已全绿 |
| O3 aarch64 编译 | `cargo build -p mystery-server --release --locked` EXIT=0（2m06s） |
| O3 对拍 | `cargo test --test wave3_gold` EXIT=0，5/5 全绿 |
| 服务健康 | PID 353000 未重启；本地 `/api/health` status=ok；公网 `https://o3.zzhappyxiaowu.dpdns.org/` HTTP 200 |

## 五、阶段3 剩余与后续

- 阶段3 剩余展示规则：`yearline_wave`（701 行）、`mystery_rules`（918 行展示型方法）、`candlestick`/`wave3` 的 service 层组装外壳（core 已完成）。
- 阶段4：40+ 字段 payload 编排（在 `analyze_bars` + 展示层积木之上补全）。
- 阶段5：scan_market 并发/写库/进度编排（接入时须解决 `data.rs::daily_bars` 不含 amount 的数据层缺口）。
- 阶段6：sector_scan 去 Python fork，全链路切换。

本轮产物为纯计算库模块，未改 handler，运行时行为不变。

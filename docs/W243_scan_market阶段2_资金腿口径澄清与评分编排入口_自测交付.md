# W243 自测交付 · scan_market 阶段2：资金腿口径澄清 + 评分编排入口 native_analyze

- 日期：2026-12-01
- 范围：`mystery-core`（纯计算核心），后端 handler / 前端零改动
- 承接：W241 阶段1（W100 放量突破大盘腿）遗留的"300436 共振评分差 5 分"已知边界

## 一、核心发现：W241"资金腿差5"是误判，实为数据时点漂移

W241 阶段1 曾记录：完整路径 600312 score 46→61 精确复现，但否决路径 300436 的共振评分 Rust=33 vs 历史金标=28（差 5），归因"资金腿低量比边界"列为已知边界。本轮三次验证推翻该判断：

1. **读 Python 资金腿源码**（`resonance.py::analyze_capital_flow`）：资金分档 = 量比≥1.8 加 12 / ≥1.5 加 8 + 成交额比≥1.6 加 5 + 换手≥3.0 加 3，与 Rust `analyze_capital_flow` **逐档一致**。
2. **O3 现跑资金分**（当前生产库，2026-11-30）：
   - 600312：量比 2.26、额比 3.56、换手 3.65 → score 20（与 Rust 一致）
   - 300436：量比 1.49（<1.5 不加 8）、额比 3.86（加 5）、换手 4.97（加 3）→ score 8（与 Rust 一致）
   - 920839：量比 1.93、额比 2.09、换手 2.26 → score 17（与 Rust 一致）
3. **Python `analyze_one_stock` 现跑**：三股 score=61/0/0、res=**75/33/42**——300436 res 现跑是 **33（=Rust）**，历史金标 28 是 job#12 生成时点的数据快照（当时 amount 含 0 脏值，额比未放大）。

结论：**Rust 评分链与 Python 现跑口径 100% 一致**；差异来自历史 payload 生成时点数据，不是算法问题。

## 二、改动明细

### 1. 金标基线修正为"现跑口径"
- `tests/fixtures/w241_gold.json`：300436 的 `gold.res` 由历史快照 28 修正为 Python 现跑 33。
- `tests/w241_volume_break.rs`：取消"否决路径 res 不严格断言"的豁免，改为**三股 score/res/year/mw 全字段严格断言**；注释重述为现跑口径与数据时点漂移说明。

### 2. 新增生产编排入口 `native_analyze::analyze_bars`
- 新文件 `mystery-core/src/native_analyze.rs`（~150 行），`lib.rs` 注册模块。
- 把 W241 测试里散落的"裸日K → 评分结果"编排固化为可复用纯函数 API：
  - `DailyBar` / `IndexSeries` / `AnalyzeInput` 输入结构；
  - `production_score_options()`：生产默认口径（volume_break / 放量倍增 1.2 / 阈值 80 / 高位 off）；
  - `resample_weekly_last()`：日K按自然周重采样（与 W241 测试逐字同源，已单测）；
  - `analyze_bars()`：内部编排 `indicators::enrich` → 周线重采样 → `ScoreInputs` → `evaluate_with_options`，输出 `ScoreResult`。
- 意义：这是 `analyze_one_stock` Rust 等价物的**评分层骨架**——server 层只需读取 K线/指数/行业数据喂入，即得 score/共振/年线/主升浪等全部评分层结论。零 I/O，与 mystery-core 边界一致。

### 3. 新增对拍测试 `tests/w242_native_analyze.rs`
- 用金标 fixture 验证生产入口 `analyze_bars` 三股 score/res/year/mw 全对齐（diff=0），证明新 API 与直接编排等价、非摆设。

## 三、自测结果

| 检查项 | 方法 | 结果 |
| --- | --- | --- |
| 资金腿逐档对齐 | 读 Python 源码 + O3 现跑三股 | 12/8/5/3 分档与 Rust 逐档一致 |
| Python 现跑金标 | `analyze_one_stock` 三股 | score 61/0/0、res 75/33/42 = Rust |
| W241 全严格对拍 | `cargo test --test w241_volume_break` | 三股 score/res 全 diff=0 |
| 生产入口对拍 | `cargo test --test w242_native_analyze` | 三股 score/res/year/mw 全 diff=0 |
| 新模块单测 | `--lib native_analyze` | 2/2（周线重采样 + 空输入安全） |
| W197 回归 | `--test score_gold` | 1/1 绿 |
| 全套测试 | `cargo test --workspace --release` | **55 项全绿**（15+1+1+1+1+1+35），0 失败 |

## 四、CI / O3 部署验证

| 项 | 结果 |
| --- | --- |
| 提交/推送 | `70422cc`（main，未 skip ci），经 O3 deploy key 推送 `310f197..70422cc → main` |
| CI | run `46533607910` **completed success**（main / 70422cc） |
| O3 代码同步 | O3 reset 到 `70422cc`；本轮仅改 mystery-core 纯计算库（新增模块 + 测试基线），未接入 handler，不改变运行时行为 |
| O3 aarch64 编译 | `cargo build -p mystery-server --release --locked` EXIT=0（1m53s） |
| O3 对拍 | `w241_volume_break` + `w242_native_analyze` 两套测试 EXIT=0，三股 score/res 全 diff=0 |
| 服务健康 | PID 353000 未重启（binary 行为不变），本地 `/api/health` status=ok、公网首页 200 |

## 五、剩余工作（全量内核路线）

评分链（indicators + scoring + capital + market + 资金腿）至此已 100% 对齐且固化为生产 API。后续阶段：
- **阶段3**：`display` 展示规则（wave3/yearline/mystery_rules/candlestick ~20KB）移植 + 对齐；
- **阶段4**：40+ 字段 payload 编排（在 `analyze_bars` 之上补全展示字段）；
- **阶段5**：scan_market 并发/写库/进度编排；
- **阶段6**：sector_scan 去 Python fork，全链路切换。

**已识别的数据层缺口（阶段5接入时须解决）**：`mystery-server/src/data.rs::daily_bars` 当前 SQL 只 SELECT `date/open/high/low/close/volume/turn`，**不含 `amount`（成交额）**；而资金腿额比+5 依赖 amount。接入 `analyze_bars` 时需新增一个含 amount 的数据读取方法（避免改动 `daily_bars` 影响现有 `/api/series`、`/api/analysis` 等端点的列结构）。指数序列同理需含 volume（W100 大盘腿已依赖）。

# W242 自测交付 · 全市场扫描 UI 精简（Excel 下载下沉台账 + 两表合并 + 不自动加载详情）

- 日期：2026-11-30
- 范围：`mystery-web/src/main.rs`（Leptos WASM 前端），后端零改动
- 触发需求（用户原话）：
  1. 删除「📥 Excel 报告下载」这个界面，在「扫描任务台账」列表中增加 Excel 表格下载链接；
  2. 「全市场扫描」不直接加载详情；
  3. 「后台任务编排」和「扫描任务台账（详情单独打开）」两个表格合并。

## 一、改动明细

全部在 `rust/crates/mystery-web/src/main.rs`，仅前端视图与信号，未触碰任何 handler / 计算内核。

### 1. 删除 Excel 下载独立区块（ScanView）
- 删除 `ScanView` 中的 `reports` signal、`/api/scan/reports` 加载闭包、`report-bar` 整块（标题「📥 Excel 报告下载」+ 4 sheet 说明 + 12 条下载 chip，约 30 行）。
- 「全市场扫描」页顶部不再出现独立的 Excel 下载条。

### 2. 全市场扫描不自动加载详情
- `load_jobs()` 移除"自动选中首个 job 并 `load_table()`"逻辑，改为只 `set_jobs(arr_of(...))`。
- 效果：进入「全市场扫描」页只显示任务入口 chips + 筛选 chips，详情表格默认空；点击 job chip（`on_job`）或筛选 chip 才按需加载。详情仍可由「扫描任务台账」的「详情↗」新标签独立打开。

### 3. 两表合并 + Excel 链接下沉台账（TaskPanel）
- 新增 `reports` signal，`load_tasks()` 内增加 `GET /api/scan/reports`，随原有 3 秒轮询一起刷新（报告扫描完成后自动出现）。
- 将原「后台任务编排」表（7 列：任务ID/标签/状态/进度/结果数/更新/操作）与「扫描任务台账（详情单独打开）」表（9 列：任务/交易日/类型/范围/成功/失败/耗时/启动/操作）合并为 **一张 10 列统一表**：
  - 列：`任务 | 来源 | 状态 | 进度 | 结果 | 交易日 | 耗时(s) | 更新 | Excel 报告 | 操作`
  - `来源` 列区分「编排」（后台任务，运行中/最近）与「扫描」（历史 job）。
  - 编排行：保留状态、进度 `done/total`、结果数 `n_results`、`updated_at`，运行中显示「终止」按钮。
  - 扫描 job 行：状态「完成」、结果 `n_ok/n_fail`、`trade_date`、`duration_sec`、`started_at`；**按 `job_id` 匹配报告生成 `report-link` 下载链接**（`{date} ({size_kb}KB)↗`，与详情页同源 `/reports/` 静态直链，4 sheet 含 MACD 明细）；操作列保留「详情↗」新标签打开。
- 标题改为「扫描任务台账（后台编排 + 历史扫描，详情单独打开）」。

## 二、自测结果

| 检查项 | 方法 | 结果 |
| --- | --- | --- |
| WASM 编译 | `cargo check -p mystery-web --target wasm32-unknown-unknown` | 通过（修复 1 处 Leptos 宏内全角标点须置于引号内的编译错误） |
| 全套测试 | `cargo test --workspace --release` | 52 项全绿（13+1+1+1+1+35），0 失败；W241 及 server 单测零回归 |
| 残留引用 | `grep reports/report-bar` | `ScanView` 无残留；`ScanDetailView`(详情页) 与 `TaskPanel`(台账) 各自持有独立 `reports` signal，互不影响 |

## 三、产物与提交

- 代码：`rust/crates/mystery-web/src/main.rs`
- 设计文档：`DESIGN_DOCUMENT.md` 第十三章更新至 W195–W242（32 份），登记 W242。
- 本交付文档同步至 `docs/`。
- 提交：见下方 CI/O3 验证章节（main 分支，未 skip ci，走 GitHub Actions）。

## 四、CI / O3 部署验证

（提交推送后补充：CI run 编号与结果、O3 aarch64 编译 + 重启 + 本地/公网 health 与页面端到端验证。）

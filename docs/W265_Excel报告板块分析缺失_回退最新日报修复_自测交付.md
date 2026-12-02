# W265 自测交付 · Excel 报告「板块分析」缺失 —— Rust 回退到最新日报修复

- 日期：2026-12-03
- 触发：用户反馈「excel 报告中没有板块分析」，场景确认选中 ①网页板块分析页空白 ②下载 xlsx 缺板块 sheet。
- 范围：`mystery-server`（`main.rs` / `native_report.rs`）+ `mystery-web`（`main.rs`），后端两处 + 前端 1 处 helper 复用。

## 一、诊断（先证伪，再定位）

| 检查项 | 实测结果 |
|---|---|
| 生产最新日报 `output/每日股票分析报告_20261202.xlsx` | **含完整 4 sheet**：`汇总报告`/`各大指数`/`行业板块`(14 列·74 个板块 + 强相关个股)/`三振诊断`；数据非空 |
| `GET /api/scan/reports`（Web 台账 Excel 链接源） | `{"items":[],"n":0}` —— 空 |
| `GET /api/scan/report-context?job_id=135/134/125/119`（板块分析页数据源） | 全部 `{"ok":false,"error":"no report"}` |
| 生产 `扫描报告_job{id}_{date}.xlsx`（Rust 两处唯一认的文件名） | 全盘 `find / -name '扫描报告_job*.xlsx'` → **一个都没有** |
| `scan_jobs` 最新 | 135（2026-12-02/watchlist），报告走 cron 的 daily 命名，不带 job_id |
| Python 原版 `mystery/apps/web/views/scan.py` | 有 `_daily_report_path()`（W162）：找不到 job 专属报告时回退到最新 `每日股票分析报告_*.xlsx` |

**结论**：数据没丢。Rust 迁移时只搬了「按 job_id 匹配 `扫描报告_job*.xlsx`」，漏了 Python W162 的「回退到最新日报」；生产 cron 日报用的是 daily 命名，于是 Web 两处都取不到文件 → 台账无 Excel 链接、板块分析页空白。属于展示/取数链路回归，与评分/信号/扫描内核无关。

附加发现：`native_report.rs` 的个股代码正则只认 `600519.SH`，而日报强相关个股写作 `sz.300364`/`bj.920021`（小写前缀·点）——即便回退到日报，明细区也会被整段过滤为空。

## 二、修复内容

### 1. `mystery-server/src/main.rs` · `scan_reports_handler`
- 输出目录改用 `MYSTERY_OUTPUT_DIR`（默认 `/home/ubuntu/stock/output`），与 `native_report` 同口径。
- 无 `扫描报告_job*.xlsx` 时，取 `output` 里 mtime 最新的 `每日股票分析报告_*.xlsx`（排除「回放」），作为 `{"job_id":0,"fallback":true,...}` 加入 items，url 指向 `/reports/` 静态直链。

### 2. `mystery-server/src/native_report.rs` · `context(job_id)`
- 找不到 `扫描报告_job{id}_*.xlsx` 时，回退到最新正式日报（排除回放），响应新增 `fallback:true`。
- 新增 `is_stock_code()`：同时识别 `600519.SH` 与 `sz.300364`/`bj.920021` 两种写法，强相关个股明细不再被误过滤。
- 新增单测 `w265_stock_code_both_formats`（两种格式 + 6 类反例）。

### 3. `mystery-web/src/main.rs`
- 新增 `match_report_links(reports, job_id)`：优先 job 专属报告，无匹配则取 `fallback:true` 的最新日报。
- 三处匹配点统一改用它：ScanDetailView 的 Excel 下载区、TaskPanel 台账的编排任务行与历史扫描行 → 任意 job 都能拿到含板块 sheet 的 Excel 链接。

### 架构约束（明确没动什么）
- 不改评分/信号/三振判定/扫描内核/DB 表结构。
- 不改报告生成逻辑（仍由 Python CLI `scan --report` 落盘 4-sheet 日报）。
- 有 job 专属报告时行为完全不变（`fallback` 不介入）。
- 对齐原版 W92/W162/W231 口径，网页所见 = Excel 下载所见。

## 三、自测

| 项 | 结果 |
|---|---|
| `cargo test --workspace --release` | 全绿（含新增 `w265_stock_code_both_formats`），0 失败（详见本节 CI） |
| 新增单测覆盖 | `sz.300364`/`sh.600519`/`bj.920021`/带空格 + `300364.SZ` 等旧格式 + `ths_881164`/`881101`/缺位/错误前缀/空串反例 |
| wasm 编译 / CI / 生产验证 | 见下方部署验证章节 |

## 四、CI / O3 部署验证

（部署后补：提交 commit、CI run、浏览器验证板块分析页 3 区块、台账 Excel 链接、下载 xlsx 含行业板块 sheet、JS 错误 0。）

## 五、边界与后续
- 日报是 cron 每日生成；某 job 无专属报告时指向的是「当前最新日报」，与该 job 的交易日可能不同（Python W162 同款语义）。若需 job 级精确对应，须恢复 job 专属报告落盘（另立需求）。
- 「4」选项待用户补充说明。

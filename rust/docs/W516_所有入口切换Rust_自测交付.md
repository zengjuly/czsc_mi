# W516 所有功能入口切换到 Rust —— 自测交付

> 时间：2026-12-04　触发：用户「坚持所有入口，都切换到 rust 上」
> 目标：把 mystery-server 内仍拉 Python CLI 的功能入口全部切到 Rust 原生实现

## 一、切换前后对比

| 入口 | 切换前 | 切换后 | 引擎 |
|---|---|---|---|
| `launch_scan`（后台扫描） | `systemd-run → czsc-mi scan --bg-task-id X --market/--watchlist --report` | `systemd-run → mystery-server --bg-scan <kind> <task_id> --bg-task-id X` | native-rust |
| 扫描报告（Excel/HTML） | Python `write_excel`+`write_html`+换手QA+指数/板块/三振 | Rust `native_scan_report::write_report`（4 sheet + HTML） | native-rust |
| 扫描完成飞书通知 | Python `scan_notify`（channel=scan） | Rust `native_scan_report::notify` | native-rust |
| `watchlist priority` | `czsc-mi watchlist priority` | Rust `native_watchlist::set_priority_rust`（直读写 watchlist.json） | native-rust |

保留入口（**不属于业务流程，且用户明确"不动数据"**）：
- `launch_rebuild`（数据维护 8 类重建）：Python `czsc-mi rebuild` —— 数据层操作，会重建行情/财务/股本，Rust 无对应原生实现，切换会破坏数据维护功能且与"不动数据"冲突。
- `mifav-sync` 钩子（watchlist 写盘后同步配置到 O2）：外部数据源同步，保留。
- crontab 数据同步脚本（marketdb auto-sync / daily_rebuild / valuation_sync / rebuild_meta / minute_macd_watch / watch_heartbeat / weekly_shares）：数据层与独立定时任务，不在本次"功能入口"切换范围。

## 二、实现要点

### W514 报告模块 `native_scan_report.rs`（新增）
- `write_report(sql, job_id, rows, kind)`：4 sheet Excel + HTML
  - 汇总报告：复用 `scan_table::build_row`（66 列，已与 Python 逐列对拍零差异）
  - 各大指数：8 只宽基，`native_market_detail::analyze_index_native`（W506 原生）
  - 行业板块：从扫描结果板块去重，逐个 `analyze_sector_native`（修复"所属板块未知"）
  - 三振诊断：`resonance::row_gates` 六门闩统计
  - 换手 QA：覆盖率 + 日期覆盖 + 站上年线统计（只读，不改排序）
  - 命名：job 专属 `扫描报告_job{id}_{date}`（W98，不覆盖 cron 日报）/ cron 正式 `每日股票分析报告_{date}`
- `notify(...)`：飞书 scan 通道文本（详情链接 + Excel 直链），UTF-8 percent-encode 对齐 Python `quote`
- 数据源源复用 Rust 原生模块，不重算评分/信号

### W516 入口切换
- `launch_scan`：参数从 `cli` 改为 `exe`（`current_exe()`），systemd-run 透传 `MYSTERY_SQL_*`/`MYSTERY_OUTPUT_DIR`/`FEISHU_WEBHOOK_SCAN` 等
- `--bg-scan` 入口：兼容 `--bg-task-id` 终止标记校验（供 pkill 兜底）
- `native_watchlist::set_priority_rust`：直读写 watchlist.json，写前备份 + mifav 触发复用 `write_items`
- 新 server 重启脚本修正：保留 `XDG_RUNTIME_DIR`/`USER`（旧 W501 脚本用 `env -i` 丢失导致 `systemd-run --user` 失败）

## 三、自测结果

### 编译与单测
- `cargo check -p mystery-server`：无 error
- `cargo test -p mystery-server`：69 passed（含 `native_scan_report` 4 项：url_encode/qa_line/diag_rows/hook_url）
- `cargo build --release -p mystery-server`：success

### O3 实测（隔离环境）
1. `--bg-scan-dry watchlist 5`：n=5, failed=0, 每只 41 字段（扫描内核零回归）
2. `--bg-scan watchlist W514t001 5`（隔离 output + 本地飞书捕获）：
   - status=done, n=5, failed=0, job_id=34
   - 报告 Excel 4 sheet 完整（汇总报告 66 列 / 各大指数 9 行 / 行业板块 6 行 / 三振诊断 9 行）
   - 飞书 sent=true，消息含详情链接 + Excel 直链，URL 编码正确

### O3 生产链路实测（Web API 触发，已恢复配置）
1. 重启 server 加载新二进制（修正 XDG_RUNTIME_DIR）
2. `POST /api/task/start {"kind":"watchlist"}`：
   - 响应 `engine: native-rust`，task_id=be8de6b8
   - **进程实测**：`mystery-server --bg-scan watchlist be8de6b8 --bg-task-id be8de6b8`（确认非 Python）
   - 台账 done, done=257, job_id=35
   - 扫描 255 只成功 / 2 只失败（数据缺失）
   - 报告落 `扫描报告_job35_20261204.xlsx/.html`
   - 换手 QA 覆盖 252/255 (99%)
   - 飞书 sent=true（本地捕获验证，未打扰真实群）
3. 测试配置已清理：删除 `feishu_webhook_scan` 测试文件、停止本地捕获、恢复 watchlist 优先级测试改动

## 四、数据铁律遵循
- 未触发 daily_rebuild / weekly_shares / valuation_sync 等数据重建
- 报告按 job 专属命名，不覆盖 cron 当日正式日报
- 扫描内核只读既有快照/日K，对拍零差异
- 测试副作用已全部回滚

## 五、结论
后台扫描这一核心业务流程已**完全脱离 Python**：从 API 入口 → 扫描内核 → 报告生成 → 飞书通知全链路 Rust 原生。生产实测确认 `engine: native-rust`，无 `czsc-mi` 进程残留。

## 六、CI 回填
- **GitHub Actions CI run #47337798987（sha=dd230b4）：success**（build-and-test 全绿）
  - Test core ✓ / Build server (native, 含 rust_xlsxwriter 新依赖) ✓ / Build web (wasm32) ✓ / Package ✓ / Upload artifact ✓
  - CI 链接：https://github.com/zengjuly/czsc_mi/actions/runs/47337798987
- 提交链：`dd230b4`（功能）→ `66d4d01`（设计文档，[skip ci]）

# W513 后台扫描引擎 Rust 化 —— 全链路 Rust 化第 1 阶段

> 时间：2026-12-04　触发：用户要求「暂时不动数据，把所有流程切换到 Rust 流程上去」
> 状态：✅ 扫描引擎纯 Rust 实现完成，30/30 对拍零差异；生产入口切换待 W514 报告生成完成后一并执行

## 一、背景与根因（承接用户前两问）

用户反馈两项：`① 为什么报告分析日期是 12-03、换手缺失`、`② 为什么走 Python，还没切 Rust 吗`。

侦察结论：
- **数据问题（非代码 bug）**：12-04 个股日线要 18:05 `daily_rebuild` 才重建，扫描 17:22 跑在前面 → 取到 12-03；股本快照 `as_of=2026-11-29` 到 12-03 只有 4 个交易日，不足 20 根门槛 → 换手缺失。用户明确「暂时不动数据」，故本阶段不改数据。
- **链路问题（真实缺口）**：自选/全市场后台扫描 `scan --market/--watchlist --report` 仍走 Python CLI（`MYSTERY_CLI_PATH=/home/ubuntu/stock/venv/bin/czsc-mi`）；已原生的是板块扫描、个股详情、指数/板块研判、观测检测、watchlist CRUD。

## 二、W513 实现内容

新增 `crates/mystery-server/src/native_bg_scan.rs`：

1. **`universe(sql, kind)`**：watchlist 读 `watchlist.json`，market 读 `stock_industry_info`（type='1' 或 NULL），归一化为 `600519.SH` 格式。
2. **`full_snapshot`**：优先读 `scan_type IN ('market','watchlist')` 的**完整 41 字段 payload 快照**（对拍零差异的关键）。
3. **`live_full_payload`**：快照缺失时 `live_payload_for_analyze`（21 字段）+ `scan_signals::classify` 补齐 20 字段（chip_low/price_pos/bull_engulf/gap_*/labels 等）。
4. **`build_scan_rows`**：只读构建 rows（不落库、不写台账），供对拍/诊断；按 score 降序。
5. **`persist_scan_ex`**：泛化落库，支持 watchlist/market 的 scan_type/scope/meta（对齐 Python `_build_scan_meta`），同类型保留最新 5 份。
6. **`bg_scan`**：完整后台扫描主入口，含 `bg_task_log` 心跳（复用已验证的 UPDATE 口径）、落库、终态。

`main.rs` 新增两个诊断 CLI：
- `--bg-scan-dry <kind> [limit]`：只读对拍，零副作用。
- `--bg-scan <kind> <task_id> [limit]`：完整扫描（含落库）。

## 三、对拍验证（核心）

| 项目 | 结果 |
|---|---|
| 只读扫描 `--bg-scan-dry watchlist 30` | n=30，failed=0，每只 **41 字段** |
| 与 Python 金标逐字段对拍 | **30/30 零差异**（含浮点 1e-9 容差、全部顶层字段） |
| Python 金标字段数 | 41（含 wave3/wave3_portfolio/yearline_wave/yearline_candidate + classify 20 字段） |
| cargo test | server **65 passed**，core **37 passed** |
| cargo build --release | ✅ 通过 |

## 四、数据安全

- 对拍全程用 `--bg-scan-dry` 只读入口，**不写库、不写台账**。
- 探索阶段曾误用 `MYSTERY_DB_PATH`  expecting 隔离，但 `SqlClient::from_env` 实际走 `MYSTERY_SQL_URL`（127.0.0.1:18610），一度写入测试 job 33；**已立即清理**（删除 scan_results/scan_jobs 中 job 33），生产库恢复 max job=32、零残留。
- 教训沉淀：后续隔离对拍必须用只读入口或独立 SQL API，禁止用 `MYSTERY_DB_PATH` 假隔离。

## 五、下一步（W514+）

- **W514 日报生成 Rust 化**：加 `rust_xlsxwriter`，复刻 Excel 4 sheet + HTML + 换手 QA 行 + 大盘滤网 + 板块/三振区块；逐字段对拍。
- **W515 换手派生/QA + 飞书通知**：迁 `sync_turnover`/`turnover_qa_stats`/`scan_notify`。
- **W516 切换生产入口**：`launch_scan` 去 Python CLI，改拉 `--bg-scan`；端到端 O3 验证后归档提交。

> 说明：生产入口切换刻意放在报告 Rust 化之后，避免「扫描切 Rust 但报告仍依赖 Python --report」造成报告缺失的功能倒退。

## 六、提交与 CI

- 代码提交：`66ae181` feat(W513)，已推送 GitHub `main`。
- CI run `47314907432`（sha `66ae181`）：**success**（build-and-test 全绿）。

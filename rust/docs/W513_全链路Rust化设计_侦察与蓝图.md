# W513 全链路 Rust 化 —— 侦察与设计蓝图

> 时间：2026-12-04　触发：用户要求「暂时不动数据，把所有流程切换到 Rust 流程上去」
> 范围：把仍在 Python CLI 的「后台扫描 → 日报生成 → 换手 QA → 飞书通知」整条链迁到 Rust

## 一、现状：链路的真实分工

后台扫描由 `task_start_handler` → `launch_scan` 拉起 `MYSTERY_CLI_PATH`（`/home/ubuntu/stock/venv/bin/czsc-mi`）执行 `czsc-mi scan --market/--watchlist --report`。该 Python 命令依次做：

1. `scan_market`：auto_sync 行情同步 → 财务预取 → 进程池/线程池逐只 `analyze_one_stock`（产出 41 字段 payload）→ wave3/yearline 附加 → 落 `scan_jobs`/`scan_results`
2. `_write_scan_report`：换手 QA 行 + 大盘滤网 + 指数/板块研判 + 三振诊断 → `write_excel`（4 sheet）+ `write_html`
3. `scan_notify`：飞书通知（xlsx 链接）

Rust 已原生：板块扫描 `--bg-sector`（W499）、个股详情、指数/板块研判（W506）、观测条件（W507-512）、watchlist CRUD（W508）、展示层派生 `scan_table`（66 列）。

## 二、能力缺口与可行性

| 能力 | Rust 现状 | 结论 |
|---|---|---|
| 逐只 payload 编排 | `assemble_payload` 产 21 字段；`scan_signals::classify` 可补 20 字段；`wave3`/`yearline_wave` 模块齐全 | ✅ 模块齐备，缺编排 |
| 41 字段完整快照 | `market_snapshot_payload` 已读 `scan_type='market'` 快照，生产库每票已有完整金标 | ✅ 可优先复用，对拍零差异 |
| 落库 | `persist_scan` 已实现（scan_type/scope/meta/keep5） | ✅ 基本可用，需泛化 scan_type |
| Excel 写 | 仅 `native_report` 用 calamine **读**；无写库 | ❌ 需加 `rust_xlsxwriter`（可联网安装） |
| HTML 写 | 无 | ❌ 需 Rust 模板渲染 |
| 换手派生/QA | `sync_turnover` 逻辑在 Python；`scan_signals` 只读 turnover_20 | ⚠️ 派生需迁；QA 只读统计可复刻 |
| 飞书通知 | 观测通知 `send_watch_table` 已有 post 消息 | ✅ 可复用扩展 |

字段对拍实测：Python 扫描 payload 41 字段；Rust `--analyze-live-native` 21 字段，缺 `chip_low/price_pos/vap_atr_break`（classify 补）、`wave3/wave3_portfolio/yearline_wave/yearline_candidate`（策略附加）、`bull_engulf/gap_*`（classify 补）。

## 三、分阶段迁移计划

- **W513 扫描入口**：新增 `native_bg_scan`，拉 Rust `--bg-scan` 子进程；优先复用 41 字段快照、缺失实时兜底；泛化 `persist_scan` 支持 watchlist/market/scope；`launch_scan` 去 Python CLI。对拍：金标 41 字段 diff=0。
- **W514 日报生成**：加 `rust_xlsxwriter`，复刻 4 sheet + HTML + 换手 QA 行 + 大盘滤网 + 板块/三振区块。对拍：Excel 逐字段 diff=0。
- **W515 换手派生/QA + 通知**：迁 `sync_turnover`/`turnover_qa_stats`/`scan_notify` 到 Rust。
- **W516 全量验证 + 文档 + 提交**：cargo test、release、O3 实测全链、docs 归档、GitHub 提交、CI 回填。

## 四、数据铁律（贯穿）

- 不动生产数据（用户明确要求）：对拍在隔离目录进行，不触发 daily_rebuild/weekly_shares。
- 指数/板块代码不通用；板块/指数优先网络、tdx_local 兜底；行情走 tdx_api。
- Excel/Web 必须含板块分析，修复「所属板块未知」。
- 每阶段独立对拍 + 自测 + O3 验证 + 文档归档 + 提交。

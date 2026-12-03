# W498 板块扫描 stocks/top10 原生化 — 自测交付

> 日期：2026-12-04　基线：W497 `a498547`
> 目标：去除 `sector_scan_panel.py` 的 `stocks` / `top10` 两个 Python 桥接，
> 与「全市场扫描 / 个股详情」共用同一套 Rust 原生口径。

## 一、背景与决策

`docs/REFACTOR_PROGRESS.md`「下一批计划」第 1 项为「去 sector_scan_panel.py 桥接」。
该脚本三个子命令中，前端实际调用的是 `top10`（同步扫描前 10 只成分股）与 `bg`
（后台全量扫描）；`stocks` 仅为内部确认股票池用，前端已走原生 `/api/sector/stocks`。

经生产库侦察确认：
- `scan_results` 覆盖全市场 5590 只 symbol，板块成分股快照覆盖率 **10/10 = 100%**；
- 快照 payload 即 `AnalysisResult.to_dict()` 全字段（20 顶层 + 增强字段），
  与个股详情 `/api/stock/analyze-live` 完全同源；
- 前端 Top10 表格只读 `symbol/name/score/advice` 四字段，快照完全覆盖。

据此确定原生化策略：**快照优先 + 实时兜底**，既与 Python `scan_market` 口径对齐，
又消除日常最频繁的两次 Python 进程调用。`bg` 后台扫描依赖 auto_sync / 三浪收尾 /
进度心跳等完整编排，保留 Python 桥接，另批原生化。

## 二、实现

### 新增 `crates/mystery-server/src/native_scan.rs`

| 函数 | 职责 | 对齐口径 |
|---|---|---|
| `symbol_of` | `sh.600519` ↔ `600519.SH` 互转 | `data::db_code_of` 逆向 |
| `sector_stocks_native` | 只读板块成分股 | `sector_scan_panel.py::cmd_stocks` 返回契约 `{ok,code,n,stocks}` |
| `snapshot_payload` | 取最新 payload 快照 | 个股详情 analyze-live 同源（`latest_payload`） |
| `live_payload` | 无快照时用 core 编排实时算 | `mystery_core::analyze_payload::assemble_payload`（W489/W497 diff=0） |
| `build_rows` | 组装 + 按 score 降序 | `_scan_market_impl` 排序 |
| `persist_scan` | 写 scan_jobs + scan_results | Python `save_scan_results`（scan_type=`sector:{name}`） |
| `scan_top10_native` | 同步扫描前 10 只 | `sector_scan_panel.py::cmd_top10` |

### 修改 `crates/mystery-server/src/main.rs`

- 注册 `mod native_scan;`
- `sector_scan_stocks_handler`：`run_sector_scan_script` → `native_scan::sector_stocks_native`
- `sector_scan_top10_handler`：`run_sector_scan_script` → `native_scan::scan_top10_native`
- `run_sector_scan_script` 保留（标注 `#[allow(dead_code)]`），供 bg 未来原生化参考

### 关键口径

1. **成分股代码格式**：`stock_sector_rel.stock_code` 为 `sh.600519`，`scan_results.symbol`
   为 `600519.SH`，`symbol_of` 统一转换，避免快照查不到。
2. **实时兜底字段**：日K取 `pctChg`（不可由 close 反推，铁律）；财务/MACD 原样透传
   （`assemble_payload` 对这两区不参与计算，仅展示）；industry_name 从 `stock_industry_info`
   兜底。
3. **写库口径**：`scan_type=sector:{name}`、`scope=sector`、`universe_n=成分股数`、
   `limit_n=10`、`n_ok=rows.len()`、`n_fail=差集`，与 Python 一致；`INSERT OR REPLACE`
   保证幂等。
4. **排序**：按 score 降序，无 score 排末尾。

## 三、自测

- `cargo check -p mystery-server --locked`：✅ 通过（native_scan 零 warning）
- `cargo test -p mystery-server --locked native_scan`：✅ 2 单测全绿
  （symbol_of 格式 / sort_rows_by_score_desc）
- `cargo build --release -p mystery-server --locked`（O3）：✅ 通过
- 生产实机对拍（O3，2026-12-04）：✅ **Rust vs Python 原版全字段 diff=0**
  - 板块 `881167`（非金属材料）：symbol 集合一致（10 只），
    name/score/advice/true_resonance 及完整 payload 递归逐字段 diffs = **0**
  - `stocks` 接口：17 只成分股，stock_code/code_name 正确
  - 写库台账：新增 `sector:非金属材料` job（scope=sector, universe_n=10, n_ok=10），
    同类型保留最新 5 份
- `cargo test -p mystery-core --locked`：core 源码本批未改动，W497 已验证 56 测试全绿

### 生产验证中发现并修复的口径坑

1. **成分股代码归一化**：前端传纯 6 位 `881167`，`stock_sector_rel` 存 `881167.TI`，
   必须用 `sector_ti_code` 归一化，否则查不到成分股（首次实测 n=0）。
2. **成分股排序口径**：Python `get_sector_stocks` 仅 `ORDER BY is_primary DESC`
   （无二级排序），初版加了 `stock_code ASC` 导致 BJ 股排到前面、top10 选错股票集。
   去掉二级排序后与 Python 网关查询顺序完全一致（sz.001296/sz.001359/sz.301071…）。
   **这正是「板块代码口径不可想当然」铁律的又一次印证**（881167 是非金属材料，
   非测试时误标的文化传媒）。

## 四、边界

- `bs_flag/divergence` 属 Python 6C 门控（czsc-core signals todo），快照路径完整保留；
  实时兜底路径该两字段留空（W497 已明确边界）。
- `bg` 后台全量扫描仍走 Python 编排，为下一批原生化目标。

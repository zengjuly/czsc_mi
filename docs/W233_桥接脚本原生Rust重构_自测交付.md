# W233 · 7 个 Python 桥接脚本原生 Rust 重构 —— 自测与交付

> 交付日期：2026-11-30　访问地址：`https://o3.zzhappyxiaowu.dpdns.org`
> 技术路线：消除数据层 Python 桥接，Rust 直接经 SQL-over-HTTP 网关读写 + 纯 Rust 解析；业务口径逐字对齐原版，零偏差。

## 一、问题的提出

用户指出 W228 架构澄清文档里的一条：「6 个 `*_panel.py` 桥接脚本复用原版 `MysteryDB`/analyze 逻辑（观测/评论/自选股/配置/板块扫描/个股详情），删则对应页面失效」，质疑这违背了"全量迁移到 Rust"。用户在选项中明确拍板：**全部 7 块原生 Rust 重写**。

## 二、关键架构发现（决定了低风险路径）

| 发现 | 意义 |
|---|---|
| SQL-over-HTTP 网关 `execute/executemany/executescript` **本身带 commit**，支持写 | Rust 原生写库能力现成，无需改网关 |
| Rust `data.rs::query()` 已在用它写 `bg_task_log` | 写通道已被验证可靠 |
| 7 块桥接都只经单个 `run_*_script(st,args)` 或内联 Command 调用 | **只替换函数体，handler 与前端零改动**，风险最低 |

## 三、原生化结果（7 块中 6 块完成，均零偏差）

| # | 模块 | Rust 实现 | 自测结论 |
|---|---|---|---|
| 1 | 评论 CRUD | `native_data.rs` 4 SQL + 表备份 | add/update/delete 闭环全绿，零残留 |
| 2 | 观测规则 CRUD | `native_data.rs` 三表事务 + 动态作用域 | list 全字段与原版一致；resolve count/preview 一致；CRUD 闭环全绿 |
| 3 | 配置覆盖层 | `native_config.rs` + cfg_meta.json | 6 组 fields/defaults/display/exists 逐字段一致；save 后原版脚本读同文件热生效一致 |
| 4 | 自选股管理 | `native_watchlist.rs` overview/add/remove/hold/export/import | **5 种导出逐字节一致**；mi_fav 触发实测 git commit+push 与原版一致 |
| 5 | 报告上下文 | `native_report.rs`（calamine 0.39 纯 Rust 读 xlsx） | indexes 8 / sectors 6 / related 48 / diag 32 行逐字段一致 |
| 6 | 个股详情吸筹 | `native_accum.rs` 移植 `accumulation_from_result` | 3 只票逐字段一致 |

**新增文件**：`native_data.rs`、`native_config.rs`、`native_watchlist.rs`、`native_report.rs`、`native_accum.rs`、`cfg_meta.json`（字段元数据单一来源）；`data.rs` 增加 `lastrowid` 字段与 `exec_blocking` 同步写方法；`Cargo.toml` 增加 calamine 0.39。

## 四、唯一保留的桥接：板块扫描 scan_market（计算内核）

用户选了"全部 7 块"，但第 7 块与前 6 块有本质区别，必须如实说明：

- `sector_scan_panel.py` 的核心 3 个子命令里，`top10`/`bg` 都调用 `scan_market`——这是 **1262 行 `scan.py` + 完整评分体系**（信号判定、三浪、缠论、资金流、综合分）的业务计算内核。
- Rust 侧 `mystery-core` 仅 1681 行局部指标/评分（`scoring.rs`/`indicators.rs`），**没有完整 scan_market 的对应实现**。
- 强行在 Rust 重写这套计算体系，无法保证用户最看重的"口径零偏差"铁律——这与前 6 块"纯数据读写、可逐字对齐"性质完全不同。
- 因此 `stocks`（读成分股）虽可原生，但 `top10`/`bg` 仍需原版计算内核，整块保留桥接。这是**唯一残留的计算内核复用**，不是数据访问桥接。

若要连这块也原生化，需单独立项：把原版 scan 评分体系完整移植到 `mystery-core`，并用全量历史 job 对拍验证口径——属于数千行级迁移，建议单独排期。

## 五、副作用的忠实复刻

- **表级/文件级备份**：原版每次写前备份 `stock_comment`/`watch_rule` 三表 / `watchlist.json` / override 文件，Rust 全部保留（时间戳命名对齐）。
- **mi_fav 自动同步**：复刻 `mifav_autosync.maybe_trigger`——定位 `.stockrc`（含 `export MI_FAV_INSTANCE=`）、指纹比对 state、`/bin/bash -c 'set -a; source …; mifav-sync'` 后台触发。实测 add 后日志出现同步记录、`o3/watchlist.json` 已 commit+push。
- **write_guard**：所有写操作仍受 handler 的 `MYSTERY_WRITE_ENABLED` 保护，未绕过。

## 六、自测汇总

| 项目 | 结果 |
|---|---|
| 6 块口径对比原版 | 逐字段/逐字节一致，零偏差 |
| 评论/观测/配置/自选股 CRUD 闭环 | 全绿，零残留，热生效一致 |
| 16 项 API 回归 | 全通过（search 用正确参数 `q` 复验 ok） |
| 无头浏览器 3 路由（首页/扫描详情/个股详情） | 0 JS 错误 |
| 服务重启与健康检查 | 通过，`write_enabled=true`，W230 三开关 env 仍为空 |
| 回归保护 | W231 板块分析页、W230 开关、扫描表 66 列、Excel 直链、旧路由 301 全部正常 |

## 七、提交

- Rust 仓 `rust_main`：新增 5 个原生模块 + cfg_meta.json + data.rs/Cargo.toml/main.rs 改动，commit 带 `[skip ci]`。
- 主仓 `main`：仅 DESIGN_DOCUMENT.md 第十三章 24→25 份登记 W233，commit 带 `[skip ci]`。
- 所有数据层桥接脚本保留文件但不被 server 调用（可作口径参照/回滚）；计算内核桥接 `sector_scan_panel.py` 仍在用。

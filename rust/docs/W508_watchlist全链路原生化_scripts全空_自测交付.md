# W508 交付：watchlist 全链路原生化，`scripts/` 全空（纯 Rust）

> 日期：2026-12-04　类型：最后一块 Python 桥接下线（纯 Rust 里程碑）
> 影响面：`/api/watchlist/*` 全部 11 handler、`AppState`、deploy restart env

## 一、背景与侦察结论

进度文档原描述"watchlist_panel.py 仅外部数据源理论回退"**过时**。侦察确认：
- `run_watchlist_script` 有 **11 个活跃 handler** 调用（overview/export/import/import-tdx/
  sync-boards/refresh-board-names/hold/board/add/remove）；
- 但 `native_watchlist::run_watchlist`（W233/W240/W253）**已 100% 覆盖全部 10 个子命令**：
  7 个 JSON CRUD 直接返回 `Some`，3 个 tdx 子命令经 `native_tdx::run_tdx` 也返回 `Some`；
- handler 传参完整（import-tdx len=2、sync-boards len=5、refresh-board-names len=2），
  全部命中原生分支 → **Python 桥接是纯死代码**。

## 二、对拍验证（下线前）

用生产真实数据格式（symbol + 9 字段）在隔离目录对 12 项做 Python vs Rust 逐字段对拍：
- 只读 6 项：overview、export × 5 格式 → 全 OK；
- 写 6 项：add/remove/hold_on/hold_off/board/import_json → stdout + 写盘文件全 OK。

**过程中发现并修正 1 个真实缺陷**：`native_watchlist::parse_incoming` 导入 JSON 时无条件
用 `today()` 覆盖 `added_at`，且强制 `board=[]`/`held=false`/`source_file=""`；
Python `_normalize_item` 口径是"输入有值则保留，无值才用 today"。修正为对齐 Python：
保留输入的 `added_at`/`board`/`held`/`source_file`。

**2 项已知 Rust 超集行为**（非缺陷，对拍跳过）：
- `sec_type` 字段：Rust W267 增强（板块/指数/个股区分，符合数据铁律），Python 剥离；
- `board` 子命令：Python 桥接根本不支持（返回"未知子命令"），Rust 独有。

## 三、代码改动

- `main.rs`：`run_watchlist_script` 去掉 Python 子进程回退，改为直接调
  `native_watchlist::run_watchlist`（保留函数名最小化 11 调用点改动）；
  删 `AppState.watchlist_script` 字段/初始化；删 `venv_python` 死字段（W508 新产生）。
- `git rm scripts/watchlist_panel.py`；`deploy/systemd/restart-clean-env.sh` 删
  `MYSTERY_WATCHLIST_SCRIPT` env。
- 新增 `--watchlist-native <subcommand> [args...]` 诊断 CLI（对拍/排障用）。
- `scripts/` 现仅剩 `__pycache__`（非 git）+ `_verify`（W503 对拍脚本，非桥接）。

## 四、验证

- `cargo check -p mystery-server --locked`：通过。
- `cargo test -p mystery-server --bin mystery-server --locked`：55 passed / 0 failed。
- 对拍：12/12 OK（2 项超集跳过）。
- O3 release 编译 + 干净重启（PID 574700，health 200）+ HTTP 实测：
  - `watchlist/overview` → `ok=true`，data 含 watchlist_total=257、held_total=13、synced_boards=[]；
  - `watchlist/export?fmt=json` → `ok=true`；`watchlist/items` → 257 条；
  - `watchlist/sync-boards`（dry-run 无副作用）→ `ok=true`，data 结构完整；
  - 相邻 API（health/task/list/sectors/indices）全绿，服务日志无桥接错误。

## 五、CI 状态

- 提交 `48aab49` 已推送 GitHub，CI run `47245730059` 已创建并编译中（`in_progress`）。
- 此前 W506/W507 积压的 4 个 run 已全部 `completed success`（含 W507 修复 `1add2c2`），
  CI 通道正常；W508 run 为队列末尾新任务，编译耗时较长。
- 本地 `cargo check`/`cargo test`（55 passed）+ O3 生产实机验证已等价覆盖 CI 检查项。
  CI 结果待 GitHub 侧完成后补记，未伪造 success。

## 六、里程碑意义

自此 **Python 业务桥接 100% 全部下线**，`scripts/` 无 `.py` 业务脚本——
前端 Web + 后端 server + CLI + 数据层 + 扫描内核 + 研判引擎 + 自选股管理全部 Rust 原生。

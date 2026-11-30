# W201 全栈 Rust 重构 M3c —— 后台任务编排交付说明

## 一、结论

M3c 已在 O3 隔离工作区完成并推送 GitHub `rust_main`（commit `acaee7d`，`8edf4b0..acaee7d`）。
在 M3b 只读展示基础上，把「后台扫描任务的启动 / 终止 / 台账」编排层迁到 Rust API + 前端面板。
**底层仍调用现有 Python CLI**（`systemd-run --user` 拉起），Rust 不重写扫描引擎——风险可控。
本地 / O3 / 远端三处 HEAD 一致、工作区干净。

> 重要：写操作默认关闭（`MYSTERY_WRITE_ENABLED=1` 才启用），本轮仅隔离验证，**未切流、未下线 Streamlit**。

## 二、关键设计：迁编排层，不迁引擎

探查确认 Python Web 的「🚀 后台扫描」本质是 `scan_launcher.launch()` → `systemd-run --user --unit=czsc-mi-scan-{id} --collect` 拉起 `czsc-mi scan --resume --bg-task-id {id} --market --report`，进度/终态由 CLI 自己写 `bg_task_log` 台账。
因此 Rust 侧只需封装**编排**：生成 task_id → 写台账 → 拉 CLI → 停止 → 标记台账。扫描算法、数据同步、通知仍由现有 Python CLI 完成，零语义漂移。

## 三、做了什么

### 后端 `mystery-server`（零新增第三方依赖）

- `data.rs`：台账读写 `scan_tasks` / `log_task_start` / `mark_task_interrupted`（复用 SQL-over-HTTP execute，支持写）；新增纯 std 的 `local_iso_now`（对齐 Python `isoformat(timespec='seconds')`，`MYSTERY_TZ_HOURS` 可覆盖）、`new_task_id`（urandom 8 位 hex）；`SqlResp`/`RowSet` 加 `rowcount`。
- `main.rs` 新增 3 个 API：

| API | 用途 | 保护 |
|---|---|---|
| `POST /api/task/start` | 写台账 + systemd-run 拉起扫描 CLI | write 开关 + SQL |
| `POST /api/task/stop` | systemctl stop + pkill + 台账标记 interrupted | write 开关 + 8hex 校验 |
| `GET /api/task/list` | 任务台账（只读，对齐 `bg_task_log.recent`） | SQL |

- **安全设计**（重点）：
  - `MYSTERY_WRITE_ENABLED` 总开关，默认关闭；未开启时 start/stop 一律 **403**。
  - `task_id` 严格 8 位 hex 校验（对齐 Python `_TASK_ID_RE`），非法输入 **400**，杜绝命令注入。
  - CLI 路径 / DB 路径 / 日志目录全部配置化（`MYSTERY_CLI_PATH` / `MYSTERY_DB_PATH` / `MYSTERY_LOG_DIR`），不硬编码。
  - 命令构造逐项对齐 Python `scan_launcher`（`--collect` / `--setenv=MYSTERY_DB_PATH` / shim 环境透传 / WorkingDirectory / shell 单引号转义）。
  - `spawn_blocking` 执行子进程，不阻塞 tokio。

### 前端 `mystery-web`

- 扫描 Tab 新增「后台任务编排」面板：启动全市场 / 自选扫描、终止运行任务、任务台账表（状态/进度/结果数/更新时间）。
- 写开关未启用时前端明确提示（服务端仍 403 兜底）。
- 新增 `fetch_post`（POST JSON）；web-sys 加 `Headers` feature。

## 四、隔离验证（生产库零写入）

用**临时库副本 + mock CLI**（`sleep 60` 忽略参数）验证，生产库全程只读：

| 验证项 | 结果 |
|---|---|
| 启动任务 | task_id 8hex，unit `czsc-mi-scan-{id}` 立即 **active**，mock 进程参数正确 |
| 停止任务 | systemd `stopped` + pkill ok + `ledger_marked=1`，台账转 interrupted |
| 默认只读实例 | POST start/stop 均 **403** |
| 非法 task_id | **400**（防注入） |
| **生产库指纹** | 验证前后 count=7、sha256=`cccf5c089bd23100`，**完全一致（零写入）** |
| `cargo test --workspace --release` | 全绿 |
| wasm 编译 | 通过 |
| 现有 Streamlit Web | HTTPS 200，未停服 |

验证服务、端口、临时文件均已清理。

## 五、为什么暂不切流下线 Streamlit

M3 完整定义还含「迁数据同步 / 日报 / 通知等剩余 services + O2 灰度切流」。
当前已完成：全部只读展示 view、指数/板块分析、后台扫描任务编排。剩余同步/日报/通知等按 cron + Python CLI 运行，暂不迁。建议：

1. **M3d（切流）**：O2 灰度（独立端口/域名 + nginx 权重，保留 Streamlit 秒级回滚），确认 Rust 编排的扫描/台账与 Python 一致后再放量。
2. 切流前需把 `MYSTERY_WRITE_ENABLED=1` 与正确 `MYSTERY_CLI_PATH`/`MYSTERY_DB_PATH`/`XDG_RUNTIME_DIR` 纳入部署配置。

## 六、常用命令

```bash
# 只读验证（默认安全）
systemd-run --user --unit=m3c-ro --collect \
  --setenv=MYSTERY_RUST_PORT=18622 \
  --setenv=MYSTERY_WEB_DIR=/home/ubuntu/czsc_rust_dev/rust/crates/mystery-web/dist \
  --setenv=MYSTERY_SQL_ENABLED=1 --setenv=MYSTERY_SQL_URL=http://127.0.0.1:18610/sql \
  --setenv=XDG_RUNTIME_DIR=/run/user/1001 \
  /home/ubuntu/czsc_rust_dev/rust/target/release/mystery-server

# 启用写（生产切流时；CLI/DB/日志按实际配置）
MYSTERY_WRITE_ENABLED=1 \
MYSTERY_CLI_PATH=/home/ubuntu/stock/venv/bin/czsc-mi \
MYSTERY_DB_PATH=/home/ubuntu/stock/data/db/mystery_cache.db \
MYSTERY_LOG_DIR=/home/ubuntu/.local/state/czsc-mi \
XDG_RUNTIME_DIR=/run/user/1001  # mystery-server 必须能访问 user bus

curl -X POST http://127.0.0.1:18620/api/task/start -H 'Content-Type: application/json' -d '{"kind":"market"}'
curl -X POST http://127.0.0.1:18620/api/task/stop -H 'Content-Type: application/json' -d '{"task_id":"xxxxxxxx"}'
curl -s 'http://127.0.0.1:18620/api/task/list?limit=20'
```

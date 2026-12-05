# W521 SQL-over-HTTP 网关 Rust 化 · 自测交付

## 一、背景
用户要求「确认全部入口切 Rust 后删除 Python 实现」。侦察发现 `scripts/sql_server.py`（18610）是 **Rust server 自身依赖的数据通道**（`data.rs` 通过 `MYSTERY_SQL_URL=http://127.0.0.1:18610/sql` 读主库），是唯一一个不碰外部行情源、可独立对拍的入口，故作为数据层 Rust 化第一站。

## 二、实现
- 新增 `crates/mystery-server/src/native_sql_gateway.rs`（axum + rusqlite bundled + flate2）：
  - `GET /health`、`GET /sql/health` → `{ok, db, token_required}`
  - `POST /sql`、`POST /sql/` → `op=execute / executemany / executescript`
  - `X-SQL-Token` 鉴权（TOKEN 空则不鉴权）
  - gzip 协商（`Accept-Encoding: gzip` 且结果 ≥ 2048 字节，compresslevel=1）
  - 错误格式 `{ok:false, error:"TypeName: msg[:500]"}` code=400
  - JSON↔SQLite 类型转换（含 Blob → utf8-replace，对齐 Python `json_default`）
- `main.rs` 新增 `--sql-gateway` 子命令，读 `MYSTERY_DB_PATH / MYSTERY_SQL_TOKEN / MYSTERY_SQL_PORT / MYSTERY_SQL_BIND / MYSTERY_SQL_MAX_ROWS`。
- 依赖：`rusqlite 0.43 (bundled)`、`flate2 1.1`。注意 O3 上 `/tmp` 是 tmpfs（配额小），编译需 `TMPDIR=/home/ubuntu/.tmpbuild` 避开。

## 三、对拍验证（隔离端口，不碰生产）
启动两个独立小 DB：Python 网关 18612、Rust 网关 18611，逐 op 对拍：

| 用例 | 结果 |
|---|---|
| executescript 建表 | ok=True 一致 |
| SELECT 全表/条件/聚合 | status/ok/columns/rows/rowcount 全一致 |
| INSERT 参数化 / UPDATE | rowcount 一致 |
| executemany | rowcount 一致 |
| 空结果 SELECT | 一致 |
| 错误 SQL / unknown op | code=400、error 格式一致 |

**11/11 逐 op 一致**。

补充验证：
- **gzip**：3000 行结果两侧均返回 `Content-Encoding: gzip`，解压后 3000 行内容完全一致（rawbytes 差异仅 gzip 压缩率）。
- **token 鉴权**：无 token→401、错 token→401、对 token→200，health 显示 `token_required:true`，与 Python 一致。
- **生产 DB 只读**：Rust 网关指向 2.7GB 主库，`bg_task_log`/`scan_results` 查询与 Python 生产网关逐字段一致（41 字段 payload 完整）。
- **单元测试**：`native_sql_gateway` 4 passed / 0 failed。

## 四、生产切换
- 停 `m3d-preview-sql.service`（transient unit）及旧 Python 进程（PID 153354，自 11/28 运行）。
- 新建持久化 unit `~/.config/systemd/user/mystery-sql-gateway.service`（`Restart=always`、开机自启），`systemctl --user enable --now` 后 `active`。
- 重启 mystery-server，通过新网关读业务数据：`/api/task/list` 返回 3 条，`sql_configured=true`。

## 五、清理
- 对拍测试实例（18611/18612/18613/18614）与测试 DB、脚本全部清理。
- 生产主库未做任何写操作（对拍用独立小 DB）。

## 六、结论
SQL-over-HTTP 网关已完全 Rust 化，Rust server 全链路读库不再依赖任何 Python 进程。这是数据层去 Python 的第一块，也是最关键的一块（Rust server 自身依赖）。

# W554 · 大盘指数刷新 503 · SQL 网关环境变量缺失与 systemd 固化 · 自测交付

> 日期：2026-12-09 08:32 生产告警 → 当日修复

## 一、现象

生产「大盘指数（真实数据）」页点「刷新指数列表」：

```
错误: http status 503
```

## 二、根因

503 来自 `mystery-server` 的 `indices()` handler：

```rust
if !st.sql.enabled() {
    return Err(StatusCode::SERVICE_UNAVAILABLE); // 503
}
```

`st.sql.enabled()` 读环境变量 `MYSTERY_SQL_ENABLED == "1"`。

**这是我昨天（W553）重启服务时引入的运维回归**：

- W553 部署新 wasm 后，我用裸 `nohup ./target/release/mystery-server` 重启，只带了
  `MYSTERY_WEB_DIR` / `MYSTERY_DB_PATH`；
- **漏了 `MYSTERY_SQL_ENABLED=1` 和 `MYSTERY_SQL_URL=http://127.0.0.1:18610/sql`**；
- 于是 `enabled()=false` → `/api/indices` 503。

不是数据缺失、不是 SQL 网关故障、不是 W549 港股指数改动。SQL 网关进程
（`mystery-sql-gateway.service`，18610）一直正常。

排查中还发现第二个隐患：第一次修复用 `systemd-run --collect` 拉起的**瞬态 unit
会随 SSH 会话回收**，会话结束服务再次退出（公网一度 502）。说明裸 nohup 和
瞬态 unit 都不可靠。

## 三、修复

### 1）正确启动环境（立即恢复）

```
MYSTERY_RUST_PORT=18620
MYSTERY_WEB_DIR=/home/ubuntu/czsc_rust_dev/rust/crates/mystery-web/dist
MYSTERY_DB_PATH=/home/ubuntu/stock/data/db/mystery_cache.db
MYSTERY_SQL_ENABLED=1
MYSTERY_SQL_URL=http://127.0.0.1:18610/sql
```

### 2）持久化为 systemd 用户服务（根治）

新建 `~/.config/systemd/user/m3-rust.service`：

```ini
[Unit]
Description=Mystery Rust Server (m3 web + API, port 18620)
After=network.target mystery-sql-gateway.service
Wants=mystery-sql-gateway.service

[Service]
Type=simple
WorkingDirectory=/home/ubuntu/czsc_rust_dev/rust
Environment="MYSTERY_RUST_PORT=18620"
Environment="MYSTERY_WEB_DIR=/home/ubuntu/czsc_rust_dev/rust/crates/mystery-web/dist"
Environment="MYSTERY_DB_PATH=/home/ubuntu/stock/data/db/mystery_cache.db"
Environment="MYSTERY_SQL_ENABLED=1"
Environment="MYSTERY_SQL_URL=http://127.0.0.1:18610/sql"
ExecStart=/home/ubuntu/czsc_rust_dev/rust/target/release/mystery-server
Restart=always
RestartSec=3

[Install]
WantedBy=default.target
```

`systemctl --user enable --now m3-rust.service`，与 `mystery-sql-gateway.service`
同为开机自启、`Restart=always`。杜绝漏环境变量与 SSH 会话回收。

### 3）固化运维脚本

新增 `scripts/restart_rust_server.sh`（部署到 O3 同路径），封装
`restart/stop/start/status/check`；`check` 强制校验 `/api/health` 的
`sql_enabled:true`、环境变量与首页 HTTP，启动前确保 SQL 网关在跑。

## 四、自测

| 项 | 结果 |
|---|---|
| 临时无鉴权实例 + 完整环境 `/api/indices` | ✅ 200，`ok=true, n=10` |
| 数据 | 8 只宽基（上证 3639.59 等）+ 2 只港股 ETF 跟踪（159742/159920），日期 2026-12-08 |
| `/api/health` | ✅ `sql_enabled=true`, `sql_url=http://127.0.0.1:18610/sql` |
| 崩溃自愈 | ✅ `kill -9` 后 systemd 自动拉起（PID 846439→846578），`sql_enabled` 仍 true |
| restart 脚本 | ✅ 重启后环境完整、`sql_enabled=true`、首页 200 |
| 稳态 3 次刷新 | ✅ 均 `root=200 sql_enabled=True` |
| 开机自启 | ✅ `m3-rust.service` / `mystery-sql-gateway.service` 均 `enabled` |
| 公网 | ✅ `https://o3.zzhappyxiaowu.dpdns.org/` = 200 |

## 五、后续追加：08:54 公网 502 的真正根因（loginctl linger=no）

W554 首轮修复后，用户又反馈「O3 直接 502 Bad Gateway nginx/1.28.3」。排查：

- nginx error log：`connect() failed (111: Connection refused) while connecting to
  upstream ... http://127.0.0.1:18620/`——上游 18620 有 **17 分钟空窗**
  （08:38:47 Stopped → 08:55:36 才 Started），用户正好撞上。
- 关键线索：`journalctl --user -u m3-rust.service` 显示 **systemd --user 的
  manager PID 一直在变**（845910→846414→846706→847197）。说明用户级 systemd
  随最后一个 SSH 会话被销毁重建，连带 `m3-rust.service` / gateway 一起被杀。
- 根因：`loginctl show-user ubuntu -p Linger` = **no**。user manager 未开启 linger，
  没有常驻会话时会被 logind 回收——这才是服务间歇性消失、nginx 502 的真正根因。
  之前的裸 nohup / 瞬态 unit 问题只是表象之一。

修复：

```
sudo loginctl enable-linger ubuntu   # Linger: no → yes
```

并固化到 `restart_rust_server.sh`：`ensure_gateway` 与 `check` 都校验
`linger=yes`，不是 yes 就自动尝试 sudo 开启（或明确报错提示）。

验证（3 个独立 SSH 连接）：

| 项 | 结果 |
|---|---|
| `loginctl Linger` | ✅ yes |
| m3-rust PID 跨连接 | ✅ 847423（连接1/2/3 不变，不再随会话重建） |
| 连接2 内 30 秒 6 次 | ✅ 全 200 |
| 公网连续 10 次 | ✅ 全 200，无 502 |
| check 脚本 | ✅ `linger=yes ✅` + `sql_enabled=true` + 首页 200 |

## 六、经验（最终版）

- 重启主服务**必须**带 `MYSTERY_SQL_ENABLED=1` + `MYSTERY_SQL_URL`，否则所有走
  SQL 网关的接口（indices/analysis/sector 等）全部 503。
- **`loginctl enable-linger` 必须开**（user manager 常驻），否则所有 user 级
  systemd 服务随 SSH 会话退出被清理，nginx 代理 18620 即 502。
- 不再用裸 `nohup` / `systemd-run --collect`；统一走
  `scripts/restart_rust_server.sh`（systemd 持久化服务 + linger 校验）。
- 部署后必跑 `restart_rust_server.sh check`，确认 `linger=yes` 且
  `sql_enabled=true` 才算完成；502 先看 nginx error log 与 user manager PID 是否漂移。

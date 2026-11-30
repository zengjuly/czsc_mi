# W199 全栈 Rust 重构 M3（第一步）—— 真实数据看板交付说明

## 一、结论

M3 第一步已在 O3 隔离工作区完成并推送 GitHub `rust_main`（commit `56b6620`，`dd82091..56b6620`）。
Rust 后端首次**只读接入真实 SQLite 主库**，用 M2a/M2b/M2c 已迁移的 mystery-core 实时计算，
前端 Leptos WASM 从 M1 的 Ping 占位升级为**真实大盘指数分析看板**。本地 / O3 / 远端三处 HEAD 一致、工作区干净。

> 重要：本步是**只读、隔离验证**里程碑，**未执行 O2 生产切流、未下线 Streamlit**。原因见第五节。

## 二、做了什么

### 后端 `mystery-server`
- 新增 `data.rs`：只读数据访问层，通过现有 **SQL-over-HTTP 通道**（`scripts/sql_server.py`）读真实库。
  用 `std::net::TcpStream` 手写极简 HTTP/1.1 POST，**零新增第三方依赖**（因 O3 的 aarch64 离线缓存缺 reqwest/quinn）。
- 新增 `analysis.rs`：读日 K → 调 `mystery_core` 的 `enrich`（M2a 指标层）+ `analyze_platform`/`analyze_stage`（M2c）→ 返回 JSON。
- 新增 API：
  - `GET /api/indices`：指数清单（code / 最新日期 / 最新收盘）
  - `GET /api/analysis?code=...&bars=300`：单标的实时分析（MA/MACD/RSI/量比 + VAP-ATR 平台 + 阶段）
  - `/api/health` 增加 `sql_enabled` / `sql_url` 状态
- 配置项：`MYSTERY_SQL_ENABLED=1`、`MYSTERY_SQL_URL`、`MYSTERY_SQL_TOKEN`。默认关闭，不影响现有部署。

### 前端 `mystery-web`
- 从 M1 的 Ping 占位改为真实看板：指数卡片列表（可点选）+ 实时分析明细（均线/MACD/平台/阶段）。
- 用 `serde_json::Value` 灵活解析，wasm 262K，trunk 编译通过。

## 三、端到端验证（O3 真实数据）

临时启动 `sql_server`（读 O3 真实 1.6M 库，至 2026-11-26）+ `mystery-server`（18620，隔离 `systemd-run --user --collect`）：

| 验证项 | 结果 |
|---|---|
| `/api/health` | ok, sql_enabled=true |
| `/api/indices` | 9 个指数，sh.000001=3476.88@2026-11-26 |
| `/api/analysis?code=sh.000001` | MA5=3514.89 / MACD dif=-60.88 / RSI=18.29 / 平台POC=3690.46 / 阶段=震荡(近低位) |
| `/api/analysis?code=sz.399006` | 创业板指完整分析正常返回 |
| 首页 / wasm 资源 | 200 / 267596 bytes |
| 现有 Streamlit Web | HTTPS 200，未停服 |

验证服务均已停止，端口 18610/18620 无残留。`cargo test --workspace --release` 全通过，无 warning。

## 四、技术取舍

- **不引入 rusqlite / reqwest**：O3 是 aarch64 且离线缓存缺 quinn、sqlite dev 头。复用现有 SQL-over-HTTP 通道 + 标准库 TcpStream，零新增依赖、可离线编译。
- **只读**：本步 API 只读，不写库、不触发扫描/同步/通知，风险可控。

## 五、为什么暂不切流下线 Streamlit

M3 的完整定义是「迁 services（扫描/同步/日报）+ Web 全功能，Web 在 O2 部署切流，下线 Streamlit」。
当前仅完成**只读查询 + 指数分析**这一小块，仍有 30+ services（扫描/同步/日报/飞书/自选/定时任务）与 15 个 Web view 未迁移。
此时切流会导致功能大面积缺失。建议后续分批推进：

1. **M3b**：迁剩余只读展示 view（扫描结果/个股详情/板块/自选）到 Rust API + 前端。
2. **M3c**：迁写操作与后台任务（扫描启动/同步/定时任务/通知）。
3. **M3d**：O2 灰度切流（新增独立端口/域名 + nginx 权重切换，保留 Streamlit 可秒级回滚），全功能验收后再下线。

## 六、常用命令

```bash
# O3 隔离验证
systemd-run --user --unit=m3-sql-test --collect \
  --setenv=MYSTERY_DB_PATH=/home/ubuntu/stock/czsc_mi/data/mystery_cache.db \
  --setenv=MYSTERY_SQL_PORT=18610 /home/ubuntu/stock/czsc_mi/scripts/sql_server.py
systemd-run --user --unit=m3-rust-test --collect \
  --setenv=MYSTERY_RUST_PORT=18620 \
  --setenv=MYSTERY_WEB_DIR=/home/ubuntu/czsc_rust_dev/rust/crates/mystery-web/dist \
  --setenv=MYSTERY_SQL_ENABLED=1 --setenv=MYSTERY_SQL_URL=http://127.0.0.1:18610/sql \
  /home/ubuntu/czsc_rust_dev/rust/target/release/mystery-server
curl -s "http://127.0.0.1:18620/api/analysis?code=sh.000001&bars=300"
systemctl --user stop m3-rust-test.service m3-sql-test.service
```

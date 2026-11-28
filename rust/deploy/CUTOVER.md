# M3d 切流操作手册（O2 生产）

## 0. 现状与目标

- 现状：用户经 `https://o2.zzhappyxiaowu.dpdns.org:18601` 访问 Streamlit（18602）。
- 目标：把流量逐步切到 Rust Web（18620），最终可下线 Streamlit。
- 铁律：**Streamlit 全程存活**，任何阶段都能秒级回滚。

## 1. 前置条件核对（切流前逐项打勾）

- [ ] `czsc-sql.service` active（`:18610`），token 在 `sql_server.env`
- [ ] `mystery-server` 二进制 + `mystery-web/dist` 已部署到 O2
- [ ] `mystery-rust.service` 已安装、enable、`health` 返回 `sql_enabled=true`
- [ ] `write_enabled=false`（灰度初期只读）
- [ ] O3 已完成只读端到端对拍（M3b）与写操作隔离验证（M3c）

## 2. 灰度阶段

### 阶段 1：独立入口验证（方案 A）
1. 启用 `gray-independent.conf`（18621 独立端口）。
2. 内部访问 `https://o2...:18621`，逐 Tab 验收：大盘指数/扫描结果/板块/自选/个股详情。
3. 对比 Streamlit 同页面数据，确认一致。
4. 保持 1–3 天，无异常进入阶段 2。

### 阶段 2：1% 权重灰度（方案 B）
1. upstream 设 `streamlit=100 rust=1`，reload。
2. 观察：Rust 容器内存、SQL 通道错误率、用户反馈。
3. 无异常 → 90:10 → 50:50。

### 阶段 3：启用写操作
1. 确认只读阶段无差异后，把 `MYSTERY_WRITE_ENABLED=1`，restart。
2. 在灰度入口验证：启动扫描（market/watchlist）→ 台账写入 → 终止 → 台账标记。
3. 对比 M3c 隔离验证的预期（8hex task_id、ledger 状态流转）。

### 阶段 4：全量
1. upstream `streamlit=0 rust=100`（或 proxy_pass 直接指 18620）。
2. 观察 1–2 周确认稳定，再考虑停 `czsc-mi-web.service`。

## 3. 回滚（任意阶段）

```bash
# 方案 B 权重：改回 streamlit=100 rust=0，nginx -s reload
# 方案 A 独立入口：删 sites-enabled/czsc-rust-gray 软链，nginx -s reload
# 服务层（可选）：systemctl --user stop mystery-rust.service
```
Streamlit 全程未停，用户零感知，回滚 < 10 秒。

## 4. 决策门（Gate）

| Gate | 条件 | 通过才进入下一阶段 |
|---|---|---|
| G1 | health 绿、5 Tab 数据对拍一致 | 阶段1→2 |
| G2 | 1% 灰度 24h 无错误/无投诉 | 阶段2→3 |
| G3 | 写操作台账与 Python 一致、生产库除台账外零写入 | 阶段3→4 |
| G4 | 全量 1–2 周稳定 | 可下线 Streamlit |

## 5. 明确不在本次范围

- 数据同步 / 日报 / 通知等 cron 驱动的 Python services（保持现状，Rust 不接管）。
- `location /sql`（O1 前端依赖）与 `/reports/`（报告下载）——保留给 nginx/Python。
- 不删除、不停用任何 Python 文件——Rust 与 Python 长期共存。

# M3d 灰度切流部署配置

本目录给出 Rust Web（Axum + Leptos）在 **O2 生产机**灰度切流的 systemd 单元。
设计原则：**与现有 Streamlit 完全隔离**——独立端口 18620、独立 unit，现有 `czsc-mi-web.service`（18601/18602）不动，可秒级回滚。

## 一、前置条件（O2 已满足）

| 依赖 | O2 现状 | 说明 |
|---|---|---|
| sql_server | `czsc-sql.service` 常驻 `:18610` | Rust 复用此通道读写，token 来自 `/home/ubuntu/.config/czsc_mi/sql_server.env` |
| 证书 | Let's Encrypt `o2.zzhappyxiaowu.dpdns.org` | 灰度入口复用同一证书 |
| Rust 二进制 | `/home/ubuntu/czsc_rust_dev/rust/target/release/mystery-server` | 由 O3 低优先级构建后 scp，或 CI 产出 |
| 前端 dist | `crates/mystery-web/dist` | trunk 构建产物 |

## 二、安装（不改现有服务）

```bash
# 1) 安装 unit（灰度端口 18620，写操作默认关闭=只读）
cp mystery-rust.service /home/ubuntu/.config/systemd/user/
systemctl --user daemon-reload
systemctl --user enable --now mystery-rust.service

# 2) 健康检查
curl -s http://127.0.0.1:18620/api/health | python3 -m json.tool
# 期望：sql_enabled=true, write_enabled=false, sql_url=http://127.0.0.1:18610/sql

# 3) 只读 API 冒烟
curl -s 'http://127.0.0.1:18620/api/indices' | head -c 300
curl -s 'http://127.0.0.1:18620/api/scan/tasks?limit=3' | head -c 300
```

此时 Streamlit（18601/18602）仍在跑，**用户访问不受任何影响**。

## 三、灰度放量（nginx 权重）

见 `../nginx/` 目录。核心是把 `location /` 的 upstream 从单一 Streamlit 改为
`Streamlit(权重 N) + Rust(权重 M)`，逐步调 M:N。回滚只需把配置切回并把权重归零。

## 四、启用写操作（确认只读无差异后）

```bash
# 编辑 unit：Environment=MYSTERY_WRITE_ENABLED=1
systemctl --user edit mystery-rust.service   # 或 sed 改文件后 daemon-reload
systemctl --user daemon-reload && systemctl --user restart mystery-rust.service
# 验证 403 保护解除；再在隔离环境验证后再放量
```

## 五、回滚（秒级）

```bash
# 1) nginx 切回纯 Streamlit（见 nginx/README.md），nginx -s reload
# 2) 停 Rust 服务（可选，保留便于继续验证）
systemctl --user stop mystery-rust.service
# Streamlit 全程未停，用户零感知
```

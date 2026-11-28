# M3d nginx 灰度配置说明

O2 生产机现有站点：
- `sites-enabled/czsc-mi`：监听 **18601 ssl**，其中 `location /` → `127.0.0.1:18602`（Streamlit），
  `location /sql` → `18610`（有 IP 白名单），`location /reports/` → 静态目录。
- 用户入口：`https://o2.zzhappyxiaowu.dpdns.org:18601`

Rust Web 灰度实例：`127.0.0.1:18620`（`mystery-rust.service`）。

## 方案 A：独立入口（推荐先做）

适合**功能验证 / 内部试用**，完全不碰生产入口，风险最低。

```bash
sudo cp gray-independent.conf /etc/nginx/sites-available/czsc-rust-gray
sudo ln -sf /etc/nginx/sites-available/czsc-rust-gray /etc/nginx/sites-enabled/czsc-rust-gray
sudo nginx -t && sudo nginx -s reload
# 访问 https://o2.zzhappyxiaowu.dpdns.org:18621 （需在防火墙/安全组放行 18621）
# 回滚：sudo rm /etc/nginx/sites-enabled/czsc-rust-gray && sudo nginx -s reload
```

## 方案 B：权重灰度（验证无差异后放量）

适合**逐步放量到真实用户**。修改 `sites-available/czsc-mi` 的 `location /`：

```nginx
# 改前
location / { proxy_pass http://127.0.0.1:18602; ... }
# 改后（其余 header 行保持不变，只换 proxy_pass 目标）
location / { proxy_pass http://czsc_web; ... }
```

并把 `gray-weighted.conf` 的 upstream 块加入 http 语境。逐步调权重：

| 阶段 | streamlit | rust | 观察 |
|---|---|---|---|
| 1 | 100 | 1 | 约 1% 流量，看 health/错误率 |
| 2 | 90 | 10 | 只读展示一致性 |
| 3 | 50 | 50 | 写操作（需 write_enabled=1） |
| 4 | 0 | 100 | 全量；Streamlit 保留待观察期后再停 |

**回滚**：把权重改回 `streamlit=100 rust=0`，`nginx -s reload`，秒级生效。

## 注意

- `/sql` 与 `/reports/` 两个 location **保持不变**——Rust 不接管这两块，避免破坏 O1 前端的 SQL 访问与报告下载。
- 权重模式下 Web 与 Streamlit 共用同一域名，Leptos CSR 前端不依赖服务端会话，可安全轮询。
- 长连接/升级 header 已保留，兼容 Streamlit 的 websocket。

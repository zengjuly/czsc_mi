# W139g — alt Web 能进等待界面但一直转圈：Streamlit WebSocket Origin/Host 拒绝

## 一、问题现象

`https://se-sto04.tryaltare.ai:25825/` 已能加载前端（白屏问题 W139e 已解决），进入"等待界面"，但内容一直刷不出来、持续转圈。

## 二、根因

Streamlit 应用日志（`/var/log/czsc_web.log`）刷屏：

```
Rejecting WebSocket connection with disallowed Origin or Host header:
origin=https://se-sto04.tryaltare.ai:25825, host=se-sto04.tryaltare.ai
```

Streamlit 1.67 对 WebSocket 连接做 Origin/Host 安全校验。前端 JS 加载后要通过 WebSocket（`/_stcore/stream`）拉取数据，但：

- 从 `se-sto04.tryaltare.ai:25825` 访问时，浏览器发的 Origin 是 `https://se-sto04.tryaltare.ai:25825`
- `is_url_from_allowed_origins()` 在 `enableCORS=true`（默认）时，只允许 localhost / 本机 IP / 白名单域名，`se-sto04.tryaltare.ai` 不在其中
- 结果 WebSocket 被 403 拒绝 → 前端拿不到数据 → 一直转圈

> 说明：nginx 已正确配置 WebSocket 反代（Upgrade/Connection 头齐全），问题不在 nginx 转发，而在 Streamlit 应用层的安全校验。

## 三、修复措施（双保险）

### 1. Streamlit 配置（主修复）

`/opt/stock/czsc_mi/.streamlit/config.toml` 的 `[server]` 段加入：

```toml
# 反代/自定义域名：关闭 CORS 与 XSRF，允许通过 se-sto04:25825 等域名访问 WebSocket
enableCORS = false
enableXsrfProtection = false
```

`enableCORS=false` 时 `is_url_from_allowed_origins()` 直接返回 True，放行所有 Origin。这是 Streamlit 反向代理/自定义域名场景的标准做法。

- 原配置已备份为 `config.toml.bak.*`
- 已重启 streamlit（旧 PID 6644 → 新 PID 10872；supervisor 后续会自动用新配置拉起）

### 2. nginx Host 头保留端口（加固）

`/etc/nginx/sites-available/alt-web`：

```nginx
proxy_set_header Host $http_host;   # 原为 $host，改为 $http_host 保留端口
```

这样 Host 头变为 `se-sto04.tryaltare.ai:25825`，与 Origin 的 netloc 一致，满足 Streamlit 的 same-origin 判定（`origin_host == host`），即使将来 CORS 默认值变化也能通过。

已 `nginx -t` 校验 + HUP reload。

## 四、验证结果

| 检查项 | 修复前 | 修复后 |
|---|---|---|
| WebSocket 握手 `/_stcore/stream` | ❌ HTTP 403 | ✅ HTTP 101 Switching Protocols |
| streamlit 日志 | 持续 `Rejecting WebSocket...` | ✅ 停止拒绝，正常 `Uvicorn server started` |
| 首页 | 200 | ✅ 200 |
| 主 JS | （W139e 已修） | ✅ 200，gzip 147622 字节 |
| healthz | — | ✅ 200 |

最终三项权威验证：**首页 200 / 主 JS 200 完整 / WS 握手 101**，全通过。

## 五、备注

- 排查中曾用不完整的 Python WS 测试脚本（发送 text 帧而非 Streamlit 要求的二进制帧）产生 `KeyError: 'bytes'` traceback，属测试噪音，非应用故障。已将 `/var/log/czsc_web.log` 归档为 `.bak.testnoise` 并清空。
- 现在浏览器应能正常刷出页面内容。若个别浏览器仍缓存旧状态，强制刷新（Ctrl+F5）即可。

## 六、相关文件

| 文件 | 改动 |
|---|---|
| `/opt/stock/czsc_mi/.streamlit/config.toml` | 加 enableCORS/enableXsrfProtection=false |
| `/etc/nginx/sites-available/alt-web` | `Host $host` → `Host $http_host` |
| `/var/log/czsc_web.log` | 测试噪音已归档清空 |

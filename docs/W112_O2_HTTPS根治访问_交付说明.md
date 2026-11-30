# W112 — O2 网站 HTTPS 根治访问问题

> 日期：2026-11-20
> 问题：`http://o2.zzhappyxiaowu.dpdns.org:18601/` 浏览器打不开

## 一、问题定位

| 检查项 | 结果 | 结论 |
|---|---|---|
| 域名解析 | `129.146.81.231`（OCI） | 正常 |
| 服务端 nginx / 后端 | active，`/_stcore/health` 200 | 正常 |
| `curl http://...:18601` | 200 | 正常 |
| `curl https://...:18601` | `SSL wrong version number` | 端口仅 HTTP |
| nginx access log | 出现 `\x16\x03\x01` 开头的 400 | **浏览器把 http 升级成 https** |

**根因**：Chrome 的「HTTPS 优先模式」/ HSTS 缓存把 `http://` 自动改写为 `https://`，而 18601 端口从未配置证书，TLS 握手直接被 nginx 拒绝。网站本身一直是好的。

## 二、一个排查误区（重要）

最初判断 80 端口是被**云平台安全组**拦截，实为误判。真实情况：

- **18601 的放行方式**：在本机 iptables INPUT 链加 `ACCEPT tcp dpt:18601`，并用 `iptables-persistent`（`netfilter-persistent save`）持久化到 `/etc/iptables/rules.v4`。
- **80 端口不通的原因**：iptables INPUT 链末尾有一条 `REJECT all`，而 80 端口没有对应的 ACCEPT 规则，被本机规则拒绝——**不是云平台安全组**。OCI 控制台无需操作。

## 三、实施的修复

1. **放行 80 端口**（供证书 HTTP-01 验证）：
   ```bash
   sudo iptables -I INPUT 1 -p tcp --dport 80 -j ACCEPT
   sudo netfilter-persistent save
   ```
   验证：外部 `curl http://域名/` → 200。

2. **安装 certbot 4.0.0**（apt），用 webroot 方式申请证书（webroot 必须是 nginx 默认 root `/var/www/html`，否则验证文件 404）：
   ```bash
   sudo certbot certonly --webroot -w /var/www/html -d o2.zzhappyxiaowu.dpdns.org \
     --email admin@zzhappyxiaowu.dpdns.org --agree-tos --no-eff-email --non-interactive
   ```
   证书：`/etc/letsencrypt/live/o2.zzhappyxiaowu.dpdns.org/`，有效期至 2027-02-18。

3. **nginx 配置**（`/etc/nginx/sites-available/czsc-mi`）：同端口 HTTP+HTTPS 用单 `listen 18601 ssl` + `error_page 497` 实现纯 HTTP 自动跳 HTTPS；保留 Basic Auth→应用层登录门的反代与 WebSocket header。原配置已备份为 `.bak.<时间戳>`。

4. **续期自动重载**：`/etc/letsencrypt/renewal-hooks/deploy/reload-nginx.sh`（`systemctl reload nginx`），certbot 自带定时续期任务。

## 四、验证结果（外部）

| 检查 | 结果 |
|---|---|
| `https://域名:18601/` | HTTP 200，SSL 验证 0（证书链有效） |
| `http://域名:18601/` | HTTP 302 → `https://域名:18601/` |
| `curl -L http://域名:18601/` | 最终 200 |
| 证书 subject | `CN = o2.zzhappyxiaowu.dpdns.org`，到期 2027-02-18 |
| `https://.../_stcore/health` | 200 |

## 五、一键安装脚本同步

`scripts/install/install_czsc_mi.sh` 增加可选 HTTPS 开关（向后兼容）：

- 新增 `WEB_TLS_DOMAIN`（默认空=纯 HTTP）、`WEB_TLS_EMAIL`。
- 第 11 步：当 `WEB_TLS_DOMAIN` 非空时，自动安装 certbot → 放行 80 → webroot 申请证书 → nginx 生成 `listen ssl + error_page 497` 配置 → 配置续期 reload hook；证书失败则回退纯 HTTP。
- `install.env.example` 补充了两个变量的说明。
- `bash -n` 语法检查通过；`--dry-run` 正确识别 HTTPS 分支。

> 注意：安装脚本里 Web 鉴权仍是 nginx Basic Auth（脚本历史逻辑），而 O2 现网实际用的是应用层登录门（`web_auth.json`，与 zz 一致凭据）。本次未改动鉴权方式，仅叠加 HTTPS；两者不冲突。

## 六、追加修复：HTTPS 后页面一直加载（WebSocket 403）

HTTPS 配好后出现"页面一直加载/转圈"。排查发现：

- nginx access log 大量 `GET /_stcore/stream → 403`
- Streamlit 日志：`Rejecting WebSocket connection with disallowed Origin or Host header: origin=https://域名:18601, host=域名`

**根因**：nginx 用 `proxy_set_header Host $host`（**不含端口**），而浏览器 WebSocket 的 `Origin` 带端口 `:18601`。Streamlit 的 XSRF 保护校验两者不一致，拒绝 WebSocket 连接，前端拿不到数据流就一直转圈。

**修复**：把 nginx 的 `proxy_set_header Host $host` 改为 **`$http_host`**（含端口），使传给 Streamlit 的 host 与浏览器 origin 一致：

```nginx
proxy_set_header Host $http_host;
```

验证：带浏览器 Origin 的 WebSocket 握手从 403 变为 **101 Switching Protocols**，Streamlit 日志无新的拒绝记录，页面正常加载。

安装脚本两处 nginx 配置块（HTTPS + HTTP 兜底）已同步此修复，`bash -n` 通过。

## 七、全部踩坑固化进一键安装脚本

`scripts/install/install_czsc_mi.sh` 已把本次所有坑固化（头部「避坑清单」+ 代码注释 + 实战总结）：

| 坑 | 现象 | 脚本中的规避 |
|---|---|---|
| 1 浏览器强制升级 HTTPS | http 页面打不开、TLS 握手失败 | `WEB_TLS_DOMAIN` 一键配 HTTPS |
| 2 80 端口被本机 iptables REJECT | 证书申请连不上 | `-I INPUT 1` 显式 ACCEPT 80 + netfilter-persistent 持久化（注释纠正"非云平台安全组"） |
| 3 certbot webroot 错误 | 验证文件 404 | 固定 `-w /var/www/html`（nginx 默认 root） |
| 4 同端口两条 listen | duplicate listen 配置失败 | 单 `listen ssl` + `error_page 497` |
| 5 Host 头不含端口 | WebSocket 403、页面一直转圈 | `proxy_set_header Host $http_host`（两处配置块） |
| 6 续期不重载 | 新证书不生效 | renewal deploy hook reload nginx |

第 12 步端到端校验也同步增强：HTTPS 模式校验 401+302 跳转、新增带 Origin 的 WebSocket 101 握手校验（坑 5 若回归会告警）。`bash -n` 通过，`--dry-run` HTTPS 分支验证通过。脚本已回传 O2。

## 八、访问方式更新

- 新地址：**`https://o2.zzhappyxiaowu.dpdns.org:18601/`**（浏览器不再报证书错误，WebSocket 正常）
- 旧 `http://` 地址会自动跳转到 https
- 登录凭据不变（应用层登录门，zeng 账号）

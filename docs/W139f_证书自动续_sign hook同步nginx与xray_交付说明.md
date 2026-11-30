# W139f — alt 证书自动续签（续签后自动同步 nginx + xray）

## 一、背景 / 要解决的问题

alt 上 `alt.zzhappyxiaowu.dpdns.org` 的证书由 acme.sh（Cloudflare DNS-01 + ZeroSSL）签发并已 `--install-cert` 到 `/etc/nginx/ssl/alt/`，crontab 里也有每天 4 次的续签检查。但存在两个缺口：

1. `Le_ReloadCmd` 为空 —— 续签后不会 reload nginx。
2. **VMess 节点（25745）用的证书副本在 `/etc/xray/certs/`**（W139d 从 nginx 证书手动复制而来），acme.sh 完全不知道它的存在，续签后不会更新 → 证书过期后节点 TLS 校验失败。

## 二、实现方案

### 1. 续签后 hook 脚本

新建 `/usr/local/bin/alt-cert-hook.sh`（root 可执行），续签成功后由 acme.sh 自动调用，依次完成：

1. 从 acme 目录读取新证书 `fullchain.cer` / `.key` / `.cer`
2. 同步到 nginx 目录 `/etc/nginx/ssl/alt/`（fullchain/key/cert，权限 644/600）
3. **同步到 xray 目录 `/etc/xray/certs/`**（alt.crt/alt.key，均 chmod 644，因 xray 以 `container` 用户运行需可读私钥）
4. `kill -HUP` nginx master（平滑 reload，不断连）
5. kill 旧 xray 进程，等 3 秒；若 supervisor 未拉起则手动启动（VMess+TLS 需重载证书）
6. 全程写日志 `/var/log/alt-cert-hook.log`

> 写入方式：本地用 Write 工具生成脚本，再 scp 传输，避免 heredoc 在双层 shell 下把 `$(date ...)`/`$*` 提前展开（首次直接 heredoc 写入曾导致脚本内容被破坏）。

### 2. 注册到 acme.sh

用 `--install-cert` 重新注册 reloadcmd（保留原路径参数）：

```bash
/root/.acme.sh/acme.sh --install-cert -d alt.zzhappyxiaowu.dpdns.org --ecc \
  --certpath /etc/nginx/ssl/alt/cert.pem \
  --keypath  /etc/nginx/ssl/alt/key.pem \
  --fullchainpath /etc/nginx/ssl/alt/fullchain.pem \
  --reloadcmd "/usr/local/bin/alt-cert-hook.sh"
```

注册后 `Le_ReloadCmd` 已写入证书 `.conf`（acme.sh 以 base64 存储）。

### 3. 现有定时任务（无需改动）

crontab 中已有：`13 0,6,12,18 * * * /root/.acme.sh/acme.sh --cron --home /root/.acme.sh`，cron 服务运行中（PID 154）。acme.sh 会在证书到期前约 30 天自动续签，续签成功后自动触发上述 hook。

## 三、验证结果

`--install-cert` 注册时 acme.sh 立即执行了一次 hook（`Reload successful`），借此完成了全流程实测：

| 检查项 | 结果 |
|---|---|
| hook 日志 6 步骤完整执行 | ✅ 同步 nginx → 同步 xray → HUP nginx(9367) → kill xray(8806) → 新 xray(10497) → DONE |
| 证书 md5 三处一致（acme源 = nginx = xray） | ✅ fullchain `72a7991f…` / key `9d009e5f…` |
| hook 重启后 xray 加载 VMess inbound | ✅ 日志 `appended inbound with tag: VMTLS-25745` |
| VMess 端到端代理（hook 重启后） | ✅ 出口 IP `13.63.157.138` |
| Web 25825 | ✅ HTTP 200 |
| 节点 25745 | ✅ OPEN |
| dry-run 续签检查 | ✅ DNS-01 配置正确（Skipping，未到续签日 2027-02-07） |
| crontab 定时任务 + cron 服务 | ✅ 均在 |

未做 `--force` 强制续签实测（避免消耗 ZeroSSL 免费签发额度）；用户确认当前验证充分。

## 四、下次续签预期行为

到 2027-02-07 前后（acme.sh 提前 ~30 天），流程将自动发生：

1. cron 触发 `acme.sh --cron` → 检测临近到期 → DNS-01 向 Cloudflare 验证 → 向 ZeroSSL 签发新证书
2. 新证书自动 `--install-cert` 到 `/etc/nginx/ssl/alt/`
3. **自动执行 hook** → 同步 xray 副本 → reload nginx → 重启 xray
4. nginx（Web）与 xray（VMess 节点）同时用上新证书，无需人工干预

## 五、相关文件

| 文件 | 作用 |
|---|---|
| `/usr/local/bin/alt-cert-hook.sh` | 续签后同步 + reload 钩子（本次新建） |
| `/var/log/alt-cert-hook.log` | hook 执行日志 |
| `/root/.acme.sh/alt.zzhappyxiaowu.dpdns.org_ecc/alt.zzhappyxiaowu.dpdns.org.conf` | acme 证书配置（含 Le_ReloadCmd、CF_Token） |
| `/etc/nginx/ssl/alt/` | nginx 证书目录 |
| `/etc/xray/certs/` | xray 节点证书副本目录 |

## 六、提醒

- 若 Cloudflare 的 `CF_Token` 失效或 alt 域名 DNS 权限变更，DNS-01 续签会失败，需更新 `.conf` 里的 `CF_Token` / `CF_Zone_ID`。
- hook 重启 xray 会造成节点秒级断连（约 3 秒），发生在续签当刻，属预期。

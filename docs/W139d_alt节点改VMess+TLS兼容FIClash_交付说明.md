# W139d alt 节点改 VMess+TLS 兼容 FIClash（2026-11-23）

## 一、背景与决策

用户反馈：alt 节点在 v2rayng 能连、FIClash（Mihomo 内核）完全连不上。
- W139b 已尝试"去掉 flow"的 VLESS-Reality 无 flow 节点 → 仍失败。
- 结论：放弃 Reality 路线，参考 O1/O2 改用 **VMess+TLS**（Mihomo 兼容性最好，v2rayng 也支持）。

约束：altare 平台只开放 25745、25825 两个公网端口，一个 Xray 端口只能跑一种协议。
决策（用户确认）：**把 25745 从 VLESS-Reality 整体换成 VMess+TLS**，v2rayng 与 FIClash 都能连，需刷新订阅。

## 二、O1 参考配置（实测读取）

O1 的 VMess+TLS（`/home/zengjuly/v2ray-node/config.json`，端口 45679）：
```json
{
  "protocol": "vmess",
  "settings": { "clients": [{"id": "...", "alterId": 0}], "decryption": "none" },
  "streamSettings": {
    "network": "tcp", "security": "tls",
    "tlsSettings": {
      "serverName": "o1.zzhappyxiaowu.dpdns.org",
      "minVersion": "1.2",
      "certificates": [{"certificateFile": ".../le.crt", "keyFile": ".../le.key"}]
    }
  }
}
```
订阅侧（O1/O2 节点）：`type: vmess, cipher: auto, alterId: 0, tls: true, servername=自己域名, skip-cert-verify: false, network: tcp`。

## 三、alt 改动

### 1. 证书
- 复用现有 `alt.zzhappyxiaowu.dpdns.org` 的 ZeroSSL ECDSA 证书（原 nginx 用）。
- 复制到 `/etc/xray/certs/alt.crt` + `alt.key`，`chmod 644`（xray 以 container 用户运行，原 key.pem 600 读不到）。

### 2. Xray 配置
- 新配置：`/etc/xray/conf/VMTLS-25745.json`
  - tag `VMTLS-25745`，端口 25745，protocol `vmess`
  - client UUID `cf71f70d-d3e6-4a93-826d-e20cf3e1a964`，alterId 0
  - `network: tcp`, `security: tls`, `serverName: alt.zzhappyxiaowu.dpdns.org`
  - 证书 `/etc/xray/certs/alt.{crt,key}`
- 原 Reality 配置 `VLESS-REALITY-25745.json` → 改名 `.disabled`（不被 confdir 加载）；另有 `.bak.reality.<时间戳>` 备份。
- `xray -test` 校验通过；xray 已重启（新 PID 8806），25745 正常监听。

### 3. 订阅（zz）
- `/home/ai/ai_runner/submerge/config.json` 的 `local_nodes`：移除两个旧 ALT Reality 节点（vision / noflow），新增单个：
  - name `🏠 ALT- VMess`
  - server `se-sto04.tryaltare.ai`, port 25745
  - uuid `cf71f70d-...`, alterId 0, cipher auto, udp true
  - tls true, servername `alt.zzhappyxiaowu.dpdns.org`, skip-cert-verify false, network tcp
- 备份 `config.json.bak.vmess.<时间戳>`；`merge.py` 重新生成订阅（exit 0）。
- 公网拉取订阅验证：节点存在，格式与 O1/O2 一致。

## 四、验证

| 检查 | 结果 |
|---|---|
| xray -test | ✅ Configuration OK |
| xray 重启 / 25745 监听 | ✅ PID 8806 |
| VMess+TLS 端到端代理（连 se-sto04:25745, SNI alt.域名, 正常证书校验） | ✅ 出口 IP `13.63.157.138` |
| 公网 25745 TLS 握手证书 | ✅ `CN=alt.zzhappyxiaowu.dpdns.org`（ZeroSSL），不再是微软伪装 |

## 五、用户操作

**刷新订阅**（或重新导入），使用节点 `🏠 ALT- VMess`。参数应与 O1/O2 同类：

```yaml
- name: 🏠 ALT- VMess
  type: vmess
  server: se-sto04.tryaltare.ai
  port: 25745
  uuid: cf71f70d-d3e6-4a93-826d-e20cf3e1a964
  alterId: 0
  cipher: auto
  udp: true
  tls: true
  servername: alt.zzhappyxiaowu.dpdns.org
  skip-cert-verify: false
  network: tcp
```

分享链接（v2rayN/Clash 通用）：
```
vmess://eyJ2IjoiMiIsInBzIjoi8J+PoCBBTFQtIFZNZXNzIiwiYWRkIjoic2Utc3RvMDQudHJ5YWx0YXJlLmFpIiwicG9ydCI6IjI1NzQ1IiwiaWQiOiJjZjcxZjcwZC1kM2U2LTRhOTMtODI2ZC1lMjBjZjNlMWE5NjQiLCJhaWQiOiIwIiwic2N5IjoiYXV0byIsIm5ldCI6InRjcCIsInRscyI6InRscyIsImhvc3QiOiJhbHQuenpoYXBweXhpYW93dS5kcGRucy5vcmciLCJhbGxvd0luc2VjdXJlIjpmYWxzZX0=
```

> 注：该链接为 base64(JSON)，解码后 v=2, ps=🏠 ALT- VMess, add=se-sto04.tryaltare.ai, port=25745, id=cf71f70d-..., net=tcp, tls=tls, host=alt.zzhappyxiaowu.dpdns.org（VMess 的 tls host 字段即 SNI）。

## 六、遗留 / 注意

- 原 Reality 节点废弃（配置 `.disabled` + 备份）。若需回退，把备份改回 `VLESS-REALITY-25745.json` 并重启 xray，同时恢复订阅 config 备份即可。
- v2rayng 需刷新订阅/重新导入才能用新 VMess 节点（旧 Reality 地址参数已失效）。
- `alt.zzhappyxiaowu.dpdns.org` 的 Web 25825 仍走 Cloudflare 边缘不通（见 W139c），Web 请用 `https://se-sto04.tryaltare.ai:25825/`（证书警告自 acceptance）。节点 25745 走直连 IP，不受影响。
- certctl/守护：xray 由 alt-supervisor 保活；新增证书 `/etc/xray/certs/` 需随 `alt.zzhappyxiaowu.dpdns.org` 证书续签同步更新（acme.sh 续签 hook 目前只更新 nginx 路径，需后续补一个复制到 xray certs 的 hook）。

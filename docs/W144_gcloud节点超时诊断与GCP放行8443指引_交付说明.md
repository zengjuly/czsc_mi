# W144 gcloud VLESS 节点超时 —— 诊断与 GCP 放行 8443 指引

## 一、结论（一句话）

节点超时的**唯一原因**是 **GCP 云平台防火墙未放行 8443 入站端口**。gcloud 上的 xray 服务端、证书、UUID、订阅配置**全部正常**，无需改动。放行 8443 后节点立即恢复。

---

## 二、诊断证据（实测 2026-11-23）

| 检查项 | 结果 | 说明 |
|---|---|---|
| xray 进程 | ✅ 正常 | pid 4214，`/home/zengjuly/tools/xray run -config .../vless-tls.json` |
| 监听端口 | ✅ 正常 | `0.0.0.0:8443`（xray 持有） |
| UUID / flow | ✅ 一致 | `2e11906f-7545-4d69-b295-7fd3adde43e8`，`xtls-rprx-vision`，与订阅定义一致 |
| 证书 | ✅ 正常 | CN/SAN 均为 `zz.zzhappyxiaowu.dpdns.org`，Let's Encrypt 签发，有效期至 2027-02-19 |
| 本机 TLS 握手 | ✅ 正常 | `openssl s_client -connect 127.0.0.1:8443 -servername zz.zzhappyxiaowu.dpdns.org` → `Verify return code: 0 (ok)` |
| **公网 8443** | ❌ **不通** | 沙箱实测：`22 OPEN`，`8443 / 443 / 8080 / 2053` 全部 `closed/filtered` |
| 服务器本机防火墙 | 无法自查 | sudo 需密码，但 GCP VM 默认靠**云平台防火墙**管控，与此无关 |
| GCP CLI 改规则 | ❌ 权限不足 | VM 的 service account `insufficient authentication scopes`，且无其他凭证可提权 |

**关键判断**：22 通而 8443 不通，是典型的 GCP VPC 防火墙只放行了 22（SSH）的表现。这是云平台层的入站规则，服务器内部无法绕过。

---

## 三、你需要做的一步：在 GCP 放行 TCP 8443

### 实例信息（已探明，直接套用）

| 项 | 值 |
|---|---|
| 项目 ID | `project-3bd991c2-e8ce-4a1d-a2d` |
| 区域 /  zone | `us-west1` / `us-west1-c` |
| VPC 网络 | `default` |
| 实例名 | `gcloud` |
| 外部 IP | `35.212.224.220` |
| 实例网络标签 | `http-server`、`https-server` |
| 待放行端口 | **TCP 8443** |

### 方式 A：控制台图形界面（推荐，最直观）

1. 打开 <https://console.cloud.google.com/net-security/firewall-manager/firewall-policies>（确认右上角项目为 `project-3bd991c2-e8ce-4a1d-a2d`）
2. 点 **「创建防火墙规则 / CREATE FIREWALL RULE」**
3. 按如下填写：
   - **名称**：`allow-vless-8443`
   - **网络**：`default`
   - **方向 / Direction**：**入站 / Ingress**
   - **操作 / Action**：**允许 / Allow**
   - **目标 / Targets**：选择 **「指定的目标标签 / Specified target tags」**，填入 `http-server`（该实例已带此标签）
   - **来源 IP 范围 / Source IP ranges**：`0.0.0.0/0`
   - **协议和端口 / Protocols and ports**：勾选 **tcp**，填 `8443`
   - 其余保持默认
4. 点 **创建 / Create**

### 方式 B：Cloud Shell 命令（更快，需你自己的 Google 账号登录）

> 注意：不能在 gcloud 服务器上用它的 service account 跑（scopes 不足）。请用浏览器打开 [Cloud Shell](https://shell.cloud.google.com/)（用你自己的账号登录），粘贴：

```bash
gcloud compute firewall-rules create allow-vless-8443 \
  --project=project-3bd991c2-e8ce-4a1d-a2d \
  --network=default \
  --direction=INGRESS \
  --action=ALLOW \
  --rules=tcp:8443 \
  --source-ranges=0.0.0.0/0 \
  --target-tags=http-server
```

看到 `Creating firewall...done.` 即成功。

> 说明：目标用标签 `http-server`（实例已有），因此无需停机改标签。若你想对所有实例开放，可去掉 `--target-tags` 那行。

---

## 四、放行后如何验证

你自己快速自检（任意联网机器）：

```bash
nc -zv 35.212.224.220 8443     # 应显示 succeeded
# 或
curl -v telnet://35.212.224.220:8443   # 应能连上
```

**放行完成后回复我一句「已放行」**，我会立即做三件事：
1. 从沙箱复测 `35.212.224.220:8443` 与域名 `gcloud.zzhappyxiaowu.dpdns.org:8443` 的连通性；
2. 用订阅的 SNI 做一次真实 TLS 握手验证；
3. 确认订阅里 `🏠 GCLOUD-VLESS` 节点无需再改配置即可使用（UUID/flow/证书均已核对正确）。

---

## 五、补充说明

- **本次未做任何配置改动**：没有改订阅、没有动 xray、没有动证书——因为服务端全部正确，盲改反而可能引入新问题。
- 若放行 8443 后客户端仍连不上（例如 Clash 对 `xtls-rprx-vision` + TLS 的兼容问题），再按实测结果排查 flow / TLS 细节；但当前阶段的唯一阻塞就是端口不通。
- 另一条备选路径（frp 中转，把节点入口挂到 O1:7000）本次未采用——它虽可立即打通，但入口多一跳、依赖 O1 在线，不如直接放行干净。如后续 GCP 侧确实无法放行，可再启用该方案。

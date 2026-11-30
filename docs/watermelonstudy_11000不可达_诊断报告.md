# 诊断报告：watermelonstudy 11000 端口公网不可达

> 排查时间：2026-11-10 18:07–18:15（GMT+8）
> 目标：`watermelonstudy-web`（HTTPS `:11000` → `127.0.0.1:11001`）

---

## 一、结论摘要

**服务本身完全健康，故障在公网入口层，不在 watermelonstudy。**

| 检查项 | 结果 |
|---|---|
| `watermelonstudy-web.service` | `active (running)` 2 天，enabled |
| nginx master / worker | PID 1731 / 1772、1786 正常 |
| node 后端 `zht-server/server.js` | PID 1727，监听 `127.0.0.1:11001` |
| 本机 `https://127.0.0.1:11000` | **HTTP 200** |
| 内网 `https://192.168.3.9:11000` | **HTTP 200** |
| 本机 IPv6 `https://zz...:11000` | **HTTP 200**（28MB 首页正常） |
| 公网 IPv4 `o1...:11000` | **连接被拒**（closed/filtered） |
| nginx error.log | 无 11-08 之后的错误 |

公网入口有两条独立链路，**两条都有问题**：

1. **IPv4（frp 映射）**：`frpc.toml` 里 11000 转发规则的 `name` 与 18000 规则**重名**，该 proxy 未被注册 → frps 未监听 11000。这是确定性问题。
2. **IPv6（直连）**：DDNS 记录与服务器当前 IPv6 完全一致、服务器自测 200，但 **11-08 18:16 之后 access.log 再无任何外部 IPv6 请求**，疑似光猫/路由器 IPv6 入站防火墙或运营商策略拦截（沙箱无全局 IPv6，无法从外部直接验证）。

---

## 二、网络拓扑（实测）

服务器**没有公网 IPv4**：`192.168.3.9/24`，网关 `192.168.3.1`，本机无 `10022` 监听（只有 `0.0.0.0:22`）——SSH 的 10022 是 frp 转发进来的。

```
IPv4 客户端 ──> o1.zzhappyxiaowu.dpdns.org (137.131.49.89, frps/VPS)
                    └─ frp 隧道 ──> 127.0.0.1:<localPort>  (本机各服务)

IPv6 客户端 ──> zz.zzhappyxiaowu.dpdns.org (240e:3a3:601:d10::e70)
                    └─ 直连本机 nginx [::]:11000

纯 IPv4 客户端（手机流量）──> Cloudflare Tunnel (443)   ← 设计上的备用通道
```

域名解析：

| 域名 | 记录 | 值 |
|---|---|---|
| `o1.zzhappyxiaowu.dpdns.org` | A | `137.131.49.89` |
| `zz.zzhappyxiaowu.dpdns.org` | AAAA | `240e:3a3:601:d10::e70`（**与服务器当前 IPv6 一致**） |

服务器 IPv6：`240e:3a3:601:d10::e70/128 scope global dynamic`；`ddns-go` 进程在跑（PID 1573，`-f 300`）。

### 公网端口对照（`o1.` = frps 侧）

| 端口 | 公网 | frpc 规则 |
|---|---|---|
| 22 | OPEN | — |
| 10022 | OPEN | `service-git` → `localPort 22` |
| 8443 | OPEN | `service-8443` |
| 10000 | OPEN | `service-10000` |
| 18000 | **OPEN** | `service-obsdata` → `localPort 18000` |
| 18501 | **OPEN** | `service-czsc-mi` → `localPort 18501` |
| 80 / 443 / 8080 / 18880 | closed | 无映射 |
| **11000** | **closed** | `service-obsdata`（第 2 条，**重名**） |

---

## 三、根因 1：frpc.toml 中 proxy 名称重复（确定）

`/etc/frp/frpc.toml`（76 行，root:root 644，修改时间 2026-10-20 18:13）末尾：

```toml
[[proxies]]
name = "service-obsdata"        # ← 第 1 条：18000
type = "tcp"
localIP = "127.0.0.1"
localPort = 18000
remotePort = 18000

[[proxies]]
name = "service-obsdata"        # ← 第 2 条：11000，名称重复！
type = "tcp"
localIP = "127.0.0.1"
localPort = 11000
remotePort = 11000
```

`grep "^name" | sort | uniq -c` 结果：`service-obsdata` 出现 **2 次**，是唯一重复项。frp 0.65.0 要求 proxy name 全局唯一，后一条不会生效 → frps 不监听 11000，与端口对照结果完全吻合。

> 注：`localIP = 127.0.0.1` 没问题，nginx 监听 `0.0.0.0:11000` + `[::]:11000`，本机 curl 已验证 200。
> 另：nginx.conf 的 `server_name zz.zzhappyxiaowu.dpdns.org` 在用 `o1.` 访问时 Host 不匹配，但因只有一个 server 块会作为默认 server 响应，**不是**拒连原因。

---

## 四、根因 2：外部 IPv6 入站疑似被拦（待用户侧确认）

`access.log` 时间线：

| 时间 | 客户端 | 结果 |
|---|---|---|
| 2026-11-08 18:14–18:16 | `240e:3a0:622:9820:...`（外部 IPv6） | `GET /api/config` **200** 多次 |
| 2026-11-08 18:16:13 | 同上 | 最后一次外部请求 |
| 2026-11-10 18:07 起 | `127.0.0.1` / `192.168.3.9` / `240e:3a3:601:d10::e70` | 仅本次排查的自测 |

说明 11-08 傍晚 IPv6 直连是通的，之后外部请求完全消失。当前 DDNS、本机 IPv6、nginx 监听均正常，因此拦点大概率在**光猫/路由器的 IPv6 入站防火墙**（家用网关默认常阻断 IPv6 入站）或运营商策略。

**沙箱只有 `::1`、无全局 IPv6，无法从外部验证该结论**，需在有 IPv6 的网络（如手机流量）上测 `https://zz.zzhappyxiaowu.dpdns.org:11000/` 确认。

---

## 五、修复方案

### 方案 A（推荐，治本）：修 frpc 重名并重启

需 **root 权限**。当前账号 `ai_runner`（uid 1001）虽在 `sudo` 组，但 `sudo` 需要密码，且 `/etc/frp/frpc.toml` 为 `root:root 644` 不可写，**我无法直接执行**。请在服务器 root 终端执行：

```bash
# 1. 备份
sudo cp /etc/frp/frpc.toml /etc/frp/frpc.toml.bak.$(date +%F)

# 2. 把第 2 个 service-obsdata 改成唯一名称
sudo python3 - <<'PY'
p = "/etc/frp/frpc.toml"
lines = open(p, encoding="utf-8").read().splitlines()
seen = False
for i, ln in enumerate(lines):
    if ln.strip() == 'name = "service-obsdata"':
        if seen:
            lines[i] = 'name = "service-watermelonstudy"'
        seen = True
open(p, "w", encoding="utf-8").write("\n".join(lines) + "\n")
PY

# 3. 重启并确认
sudo systemctl restart frpc
sudo systemctl is-active frpc
grep -n "11000\|service-watermelonstudy" /etc/frp/frpc.toml
```

从公网验证：`nc -z -w 5 o1.zzhappyxiaowu.dpdns.org 11000 && echo OK`，
再 `curl -k https://o1.zzhappyxiaowu.dpdns.org:11000/` 应返回 200。

**若改名重启后仍不通**，还有第二个拦点需查（都在 frps 服务端 `137.131.49.89`）：
- `frps.toml` 的 `allowPorts` 白名单是否包含 `11000`；
- 云主机安全组/防火墙是否放行 TCP 11000。

### 方案 B：IPv6 链路

在光猫/路由器放行 IPv6 入站到 `240e:3a3:601:d10::e70` 的 TCP 11000；或在有 IPv6 的网络确认 `https://zz.zzhappyxiaowu.dpdns.org:11000/` 是否可达，以区分「防火墙拦截」与「用户侧网络无 IPv6」。

### 方案 C：走 Cloudflare Tunnel（已在运行）

`cloudflared.service` 自 11-08 起 `active`，`install_tunnel.sh` 注释说明该隧道就是为「家里宽带 IPv4 入站全封（CGNAT）、纯 IPv4 手机打不开」而建的，由服务器主动外连、提供标准 443 公网地址。如果 Cloudflare 侧已配好 hostname，纯 IPv4 客户端应走该入口，**不依赖 11000**。

### 不可行的绕行方案

曾考虑在已开放的 `18501`（czsc-mi 用户级 nginx）上加 `/watermelon/` 子路径反代到 `11001`。但学习台前端使用**绝对路径** `fetch('/api/addr', ...)`，子路径反代会 404，除非同时改前端 HTML，故不建议。

---

## 六、权限与未验证项

- 本次排查全程**只读**，未改动任何配置、服务、代码或数据。
- `journalctl -u frpc/cloudflared` 因权限不足无法读取；`sudo iptables/ip6tables` 需密码，故本机与网关防火墙规则未能直接查看。
- frps 服务端（137.131.49.89）的 `allowPorts` 与安全组无法从当前内网服务器查看。
- 沙箱无全局 IPv6，外部 IPv6 入站连通性未能实测。

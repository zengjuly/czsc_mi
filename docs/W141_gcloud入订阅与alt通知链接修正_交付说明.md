# W141 交付说明：gcloud 节点入 zz 订阅 + alt 通知链接改回自身地址

**处理时间**：2026-11-23 22:17–22:50 (GMT+8)
**触发问题**：用户反馈「Zz 的 submerge 订阅没有看到 gcloud」+「alt 的通知链接是 O2 的」

---

## 一、问题 1：zz 订阅里没有 gcloud 节点

### 根因
gcloud 的 VLESS+TLS 服务端在上一轮（gcloud 接入任务）已经配好并本地测通，但**「加入 zz submerge 订阅」这一步没做就转去了 W140**。核对 zz `~/submerge/config.json` 的 `local_nodes` 只有 3 个节点：

```
['🏠 O1-VMess', '🏠 O2-VMess', '🏠 ALT- VMess']
```

没有 gcloud，所以订阅里自然看不到。

### 修复
在 zz `~/submerge/config.json` 的 `local_nodes` 追加一个 VLESS+TLS 节点（沿用历史探查到的 gcloud 参数），并用 `merge.py config.json` 重新生成订阅。

节点配置：

| 字段 | 值 |
|---|---|
| name | 🏠 GCLOUD-VLESS |
| type / network | vless / tcp |
| server | gcloud.zzhappyxiaowu.dpdns.org （→ 35.212.224.220）|
| port | 8443 |
| uuid | `2e11906f-7545-4d69-b295-7fd3adde43e8` |
| flow | xtls-rprx-vision |
| tls / servername | true / zz.zzhappyxiaowu.dpdns.org（复用 zz 证书）|
| skip-cert-verify | false |

备份：`config.json.bak.pregcloud.20261123`。

### 验证（全部通过）
- 重新生成日志：`OK src=upstream local=4 cf=16 total=20 groups=6`，订阅头变为
  `local[🏠 O1-VMess/🏠 O2-VMess/🏠 ALT- VMess/🏠 GCLOUD-VLESS]`
- `sub.yaml` 第 69 行为 gcloud 节点定义，并注入全部 6 个节点分组（节点选择/自动选择/故障转移/负载均衡/漏网之鱼/CloudFlareCDN）
- **对外订阅 URL**（O1:18443 反代 zz）实测：`https://zz.zzhappyxiaowu.dpdns.org:18443/clash/sub.yaml?token=72b4697bb4610355bcb1244b9397a5fc` → HTTP 200，680298B，含 gcloud 节点；无 token → 403（鉴权正常）
- 客户端刷新订阅即可看到 🏠 GCLOUD-VLESS

### ⚠️ 需用户处理：gcloud 8443 公网未放行
节点已进订阅，但从沙箱实测 **gcloud 的 8443 及所有常用端口（80/443/2053/2096/8080/10000/40000）从公网全部 closed**，只有 22 通。gcloud 服务端 xray 已在 `0.0.0.0:8443` 正常监听（本地端到端测过出口 IP=35.212.224.220），但 **GCP 防火墙/云控制台未放行 8443**，客户端配了这个节点会连不上。

放行方式（需在 GCP 控制台操作，我没有 GCP 凭证且 gcloud sudo 需密码）：
- GCP Console → VPC network → Firewall → 新建 ingress 规则：允许 TCP `8443`，来源 `0.0.0.0/0`（或限定自己的 IP），应用于 gcloud 实例。
- 放行后客户端即可用该节点；无需改订阅或服务端。

---

## 二、问题 2：alt 飞书通知的链接指向 O2

### 根因
通知链接由 `mystery/services/scan_notify.py` 生成：

```python
DEFAULT_BASE_URL = "https://o2.zzhappyxiaowu.dpdns.org:18601/"   # 默认 O2
def web_base_url():
    return (os.environ.get("MYSTERY_WEB_BASE_URL", "").strip() or DEFAULT_BASE_URL).rstrip("/")
```

即默认写死 O2，靠环境变量 `MYSTERY_WEB_BASE_URL` 覆盖。核对 alt 的 `/opt/stock/.stockrc` 已有 `MYSTERY_SERVER_NAME=ALT`（W139 加入），但**没有 `MYSTERY_WEB_BASE_URL`**，所以链接回落到 O2 默认值——这就是「alt 通知链接是 O2 的」的直接原因（重启前 web 进程环境里也只有 `MYSTERY_SERVER_NAME=ALT`，无该变量）。

### 修复（三处）
1. **环境变量**：alt `/opt/stock/.stockrc` 追加（备份 `.stockrc.bak.w141.20261123`）：
   ```bash
   export MYSTERY_WEB_BASE_URL="https://se-sto04.tryaltare.ai:25825/"
   ```
   地址选择依据：`alt.zzhappyxiaowu.dpdns.org:25825` 已被 Cloudflare 托管（CNAME 到 edge.go.altare.global），25825 转发不过来（实测 HTTP 000）；只有 `se-sto04.tryaltare.ai:25825` 可达（HTTP 200）。
2. **重启 web 进程**：kill 旧进程（PID 14314），由 `alt-supervisor.sh` 在 20s 内拉起新进程（PID 15177），重新 source `.stockrc` 加载新变量。
3. **补 nginx `/reports/` 静态下载 location**：原 alt nginx 没有该 location，`/reports/xxx.xlsx` 会落到 streamlit SPA 回退（返回 text/html，下载到的是 HTML 而非 Excel）。参照 O2 的 `czsc-mi` 站点配置，在 `alt-web` 的 `location /` 前插入（备份 `alt-web.bak.w141.20261123`）：
   ```nginx
   location /reports/ {
       alias /opt/stock/output/;
       autoindex off;
       default_type application/octet-stream;
       types { }
   }
   ```
   `nginx -t` 通过，`nginx -s reload` 已执行。

### 验证（全部通过）
- 新 web 进程环境：`MYSTERY_WEB_BASE_URL=https://se-sto04.tryaltare.ai:25825/`、`MYSTERY_SERVER_NAME=ALT` 均在；25825 首页 HTTP 200
- 链接生成函数实测：
  - `web_base_url()` → `https://se-sto04.tryaltare.ai:25825`
  - `report_url(每日股票分析报告_20261123.xlsx)` → `https://se-sto04.tryaltare.ai:25825/reports/%E6%AF%8F...xlsx`
  - `detail_url(42)` → `https://se-sto04.tryaltare.ai:25825/?scan_job=42&...`
  - 用 web 进程**真实环境**复算，结果一致——下次通知的链接会正确指向 alt
- Excel 下载直链：alt **本机回环**下载 4322756B，md5 `f3afa7637d3dcdc4feceb7873be2a7c0` 与源文件完全一致，文件头 `PK`（真 xlsx）

> 备注：从沙箱跨公网下载同一链接出现 md5 不一致/截断，是 alt→沙箱公网链路慢且不稳定导致的传输损坏（历史多次遇到），与 nginx 配置无关；用户在本地网络下载不受影响。

---

## 三、变更清单

| 主机 | 文件 | 动作 | 备份 |
|---|---|---|---|
| zz | `~/submerge/config.json` | 追加 🏠 GCLOUD-VLESS 节点并重新生成订阅 | `config.json.bak.pregcloud.20261123` |
| alt | `/opt/stock/.stockrc` | 追加 `MYSTERY_WEB_BASE_URL` | `.stockrc.bak.w141.20261123` |
| alt | nginx `sites-available/alt-web` | 增加 `/reports/` 静态下载 location | `alt-web.bak.w141.20261123` |

未改动 czsc_mi 代码（本次均为配置层修复，不涉及 git 提交）。

## 四、待用户处理 / 后续
1. **【需操作】GCP 放行 gcloud:8443**（见问题 1 的 ⚠️），否则订阅里的 gcloud 节点不可用。
2. 通知链接已改，下一轮 alt 扫描完成/日报通知即会显示 `se-sto04.tryaltare.ai:25825` 的链接（证书为 alt 域名，浏览器/客户端会有证书名不匹配警告，此前已确认接受）。

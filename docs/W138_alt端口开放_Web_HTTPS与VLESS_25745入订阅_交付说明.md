# W138 alt 端口开放：Web HTTPS + VLESS 25745 入订阅（2026-11-23）

## 一、用户需求与域名规则（关键）

altare 控制台新开放两个端口，用户明确的**域名绑定规则**：

| 端口 | 用途 | 域名 |
|---|---|---|
| **25825** | czsc_mi Web | `alt.zzhappyxiaowu.dpdns.org`（**仅此端口用此域名**） |
| **25745** | VLESS Reality 节点 | 其他端口统一用 `se-sto04.tryaltare.ai` |

> ⚠️ 踩坑：过程中一度把 VLESS 订阅节点写成 `alt.zzhappyxiaowu.dpdns.org`，被用户纠正；`alt.` 域名只绑 25825，不能给 25745 用。已改回 `se-sto04.tryaltare.ai:25745`。

---

## 二、VLESS 节点：17220 → 25745（已入订阅）

### 改动
| 项 | 旧 | 新 |
|---|---|---|
| 监听端口 | 17220 | **25745** |
| 节点地址 | `o1.zzhappyxiaowu.dpdns.org:17220`（经 O1 frp） | `se-sto04.tryaltare.ai:25745`（直连 alt） |
| 加密 | VLESS + Reality，SNI `www.microsoft.com` | 不变 |
| UUID | `7a37848a-ebad-4633-a115-c84d7d87f677` | 不变 |
| publicKey | `bCieklaEtauPisPrQyMdpNs2GH5TkFIzrS9w54hjKBo` | 不变 |

- 配置文件：`/etc/xray/conf/VLESS-REALITY-25745.json`（原 `17220.json` 备份为 `.bak.25745`，后缀非 `.json` 不会被 confdir 重复加载）
- zz submerge：`/home/ai/ai_runner/submerge/config.json` 的 `local_nodes` 里 ALT 节点 server/port 更新，用 crontab 同款命令重新生成：
  ```
  /usr/bin/python3 merge.py /home/ai/ai_runner/submerge/config.json --quiet
  ```

### 验证
- `se-sto04.tryaltare.ai:25745` Reality 握手实测 → 返回微软伪装证书 ✅
- 订阅 HTTPS 拉取 `https://zz.zzhappyxiaowu.dpdns.org:18443/clash/sub.yaml?token=…` → HTTP 200，节点 `🏠 ALT- Reality / se-sto04.tryaltare.ai:25745` ✅

---

## 三、czsc_mi Web：25825 HTTPS（已配通）

### 方案
25825 是**四层端口直通**（和 25745 一样，控制台开通），TLS 在容器内终结：

```
公网 :25825 → nginx (25825 ssl, LE 证书) → 127.0.0.1:18601 Streamlit
```

### 实施
1. **装 nginx**（apt，proot 无 systemd，用 setsid 启动）；`worker_processes 2`（否则按 48 核起 48 worker）
2. **装 acme.sh**（Gitee 镜像），复用 zz 的 CF token 走 DNS-01 签 ECDSA 证书：
   - 域名 `alt.zzhappyxiaowu.dpdns.org`，CA ZeroSSL，到期 **2027-02-21**，acme.sh 自动续签
   - install-cert 到 `/etc/nginx/ssl/alt/{cert,key,fullchain}.pem`
3. **nginx 配置** `/etc/nginx/sites-available/alt-web`：listen 25825 ssl，反代 `127.0.0.1:18601`，带 WebSocket/Upgrade 头
4. **纳入守护**：`/usr/local/bin/alt-supervisor.sh` 增加 `start_nginx()` 与 `pgrep -x nginx` 检查（备份 `.bak.prenginx`）

### 验证（容器内）
- `https://127.0.0.1:25825/` → HTTP 200（Streamlit 首页 7863B，10ms）✅
- TLS 证书 CN=`alt.zzhappyxiaowu.dpdns.org`，issuer=ZeroSSL ECC DV CA 2 ✅
- 杀 nginx 后 supervisor 20s 内自动拉起 ✅

> ⚠️ 公网侧 `https://alt.zzhappyxiaowu.dpdns.org:25825/` 从沙箱/O2 测不通，属沙箱无公网出口 + altare 边缘接入限制，**需用户在自己网络验证**。容器内链路已 fully verified。

---

## 四、过程中的坑与纠正（重要）

1. **误判东方财富限流**（W136）：W136 里"MACD 因东方财富 Push2RateLimitError 限流"是**错的**。真相：分钟数据源一直是 tdx-web REST（localhost:8080），那个报错是我手动排查时临时写的 akshare 测试脚本报的，被错误归因到定时任务。真正原因是 alt 容器 13:49 重启后 tdx-web:8080 没纳入 supervisor、连接被拒（`fail:249` 仅 0.4s）。本轮未处理 tdx-web（用户未要求）。

2. **误改 DNS**：曾把 `alt.zzhappyxiaowu.dpdns.org` 的 CNAME（`edge.go.altare.global`）改成 A 记录 `13.63.157.138`，后发现用户说该域名只绑 25825、走 altare 边缘，**已恢复原 CNAME**。当前 DNS 未变。

3. **pkill 误伤 supervisor**：`pkill -f "/etc/xray/bin/xray run"` 和 `pkill -f "..."` 会匹配到 ssh 命令自身/ supervisor 脚本命令行，导致 supervisor 被误杀、所有服务停摆。教训：用精确 PID 或 inode 反查，不要用宽泛 `-f` 匹配。已全部恢复。

4. **Streamlit 静态文件 hardlink 失效**：proot 容器里 `/opt/venv/.../streamlit/static/index.html` 是 hardlink（link count 2），supervisor 用 `bash -c` 启动时解析失败报 `File does not exist` → 500。修复：`cp` 覆盖断开 hardlink（link count 1），重启 Streamlit 后稳定。

5. **supervisor 重复实例**：多次重启产生 2 个 supervisor，已清理到唯一 1 个（精确 PID 6000 类）。

---

## 五、最终状态

| 服务 | 端口 | 状态 |
|---|---|---|
| VLESS Reality | 25745 | ✅ 入订阅（`se-sto04.tryaltare.ai:25745`） |
| Web HTTPS | 25825 | ✅ nginx+LE 证书→18601 |
| Streamlit Web | 18601 | ✅ 200（hardlink 修复后稳定） |
| SSH | 25887 | ✅ |
| xray api | 4436 | ✅ |
| supervisor | — | ✅ 唯一实例，守护 xray/cron/nginx/web |
| 证书自动续签 | — | ✅ acme.sh cron，下次 2027-02-07 |

## 六、待用户确认
- 公网侧 `https://alt.zzhappyxiaowu.dpdns.org:25825/` 是否可达（容器内已通，需用户本地网络验证）。
- 25745 端口映射是否已生效（订阅已配、Reality 握手从公网实测通，说明已生效）。

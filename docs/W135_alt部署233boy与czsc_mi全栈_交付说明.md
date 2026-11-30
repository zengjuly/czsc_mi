# W135 交付说明：alt 部署 233boy 节点 + czsc_mi 全栈（独立库）

> 时间：2026-11-23 · 目标机：alt（`root@se-sto04.tryaltare.ai:25887`，宿主 `13.63.157.138`）
> 关联：W134（四机拓扑）、W118（submerge/订阅）

## 一、三项任务结论

| # | 任务 | 结果 |
|---|---|---|
| 1 | alt 纳入网络拓扑 | ✅ 见 W134，四机对照表 + 通道台账 |
| 2 | 233boy 部署 + TLS 加密节点接入 zz submerge | ✅ 已部署 VLESS-Reality 加密节点，作为占位加入订阅（公网入口按你要求暂不打通） |
| 3 | czsc_mi 全栈部署到 alt（独立库 + Web + 定时任务 + 飞书 + HTTP） | ✅ 全部完成并验证 |

## 二、alt 环境关键约束（决定了部署方式）

- **proot 沙箱容器**：PID 1 = tini，**无 systemd**（装了也用不了）；无 docker.sock、无 iptables、无原生 crontab。
- **公网只有 SSH 25887**：容器内其他端口（17220/18601 等）从公网全部 closed，无法直接对外。
- **资源极强**：48 核 / 373G 内存 / 985G 磁盘。
- 出网正常，Python 3.14.10 经 uv 安装（与 O2 的 3.14.4 同 ABI）。

因此：所有常驻服务用**自写 supervisor + setsid** 守护；进程崩溃 20 秒内自动拉起。

## 三、任务 2：233boy + Reality 节点

### 部署内容
- 233boy Xray v1.21（脚本 + Xray 26.11.9 内核）装在 `/etc/xray`。
- 节点：**VLESS + Reality**（加密，无证书依赖）
  - 端口 `17220`，SNI/伪装 `www.microsoft.com`，flow `xtls-rprx-vision`，fingerprint chrome
  - UUID `7a37848a-ebad-4633-a115-c84d7d87f677`
  - PublicKey `bCieklaEtauPisPrQyMdpNs2GH5TkFIzrS9w54hjKBo`
  - Reality 握手实测：连 17220 返回 `www.microsoft.com` 合法证书（伪装生效）
- 守护：`/usr/local/bin/alt-supervisor.sh` 保活 xray。

### 公网入口：按你的决定"暂不公网可达"
- 曾尝试经 O1 frp 映射 `O1:17220 → alt:17220`（验证过 Reality 握手正常、公网可达），但你明确选择去掉 → **已移除 frpc、禁用配置、关闭隧道**，O1:17220 已释放。
- 节点已作为**占位**写入 zz 的 `~/submerge/config.json` 的 `local_nodes`（名 `🏠 ALT- Reality`），并已 re-merge 进订阅。
- ⚠️ 该节点当前 server 写的是 `o1.zzhappyxiaowu.dpdns.org:17220`，但隧道已关 → **客户端暂时连不上**，仅占位。将来要启用二选一：
  1. 恢复 frp：alt 重装 frpc（配置在 `/opt/frp/frpc.toml.disabled`），映射 O1:17220；
  2. alt 平台若开放端口映射，把节点 server 改为 `13.63.157.138:<映射口>`，并把 config.json 里 server 同步改掉再 re-merge。
- zz 订阅（HTTPS，带 token）拉取正常：HTTP 200 / 680007 字节，可看到 `🏠 ALT- Reality`。

## 四、任务 3：czsc_mi 全栈（独立库）

### 部署布局（alt）
```
/opt/stock/
  czsc_mi/              代码（12M，mystery 0.10.60 editable）
  Financial-API/        数据源（707M，marketdb 0.1.0 editable）
  venv/                 Python 3.14.10 + 95 依赖
  data/db/mystery_cache.db   独立数据库 2.7G（从 O2 拷贝）
  data/logs/  output/
  .stockrc              路径已改为 /opt/stock（原 O2 /home/ubuntu 路径已修正）
  /.stockrc → /opt/stock/.stockrc   （符号链接，适配脚本路径推导）
  /opt/venv → /opt/stock/venv
/root/.config/czsc_mi/
  feishu_webhook        从 O2 拷贝，实测发送成功（StatusCode 0）
  web_auth.json         从 zz 拷贝（user=zeng，与 zz/O2 同一口令）
```

### 运行的服务（均由 alt-supervisor 守护，20s 巡检）
| 服务 | 端口/方式 | 状态 |
|---|---|---|
| czsc_mi Web（Streamlit） | HTTP `0.0.0.0:18601` | ✅ index/health 均 200 |
| cron（定时任务） | 守护进程 | ✅ 4 条任务已装 |
| Xray Reality（节点） | 17220 | ✅ 常驻 |

### 定时任务（crontab，路径已适配 alt）
```
30 17 * * 1-5  marketdb auto-sync          行情库同步
0  18 * * 1-5  daily_feishu.sh             收盘日报 + 飞书
0  10 * * 0    weekly_shares.sh            每周自选股同步
1,31 9-15 * * 1-5 minute_macd_watch.sh    分钟 MACD 盘中监控
```

### 验证结果（全部通过）
| 项 | 结果 |
|---|---|
| Web HTTP | `http://127.0.0.1:18601` index=200、health=200 |
| 登录门 | web_auth 已配置（zeng），与 zz/O2 同口令 |
| 数据库 | watchlist 53、scan_results 42856、sector_meta 708 |
| CLI | `czsc-mi --help` 正常 |
| **完整分析** | `czsc-mi analyze --stock 000001 --quick` 成功：平安银行 12.22、score 49、缠论笔/中枢、K线形态、板块/财务数据齐全 |
| 飞书通知 | webhook 直连发送 StatusCode 0 |
| 时区 | 已设 `Asia/Shanghai`（CST），符合东八区要求 |
| 进程守护 | supervisor 每 20s 巡检，xray/cron/web 崩溃自动拉起 |

## 五、已知限制 / 待办

1. **Web 仅内网可达**：按你"HTTP 优先 + 暂不公网"的决定，18601 只在容器内/内网可访问。公网访问需后续借道 O1（frp 映射或 nginx 反代）+ 配 HTTPS 证书。
2. **Reality 节点占位、暂不可用**：见第三节，frp 已移除，待定暴露方案。
3. **数据源同步**：alt 持有的是部署时点的独立库快照（2.7G）。若需与 O2 持续一致，需另建定期同步机制（本次未做，按"独立持有"要求）。
4. **交易日历告警**：`tool_trade_date_hist_sina` 更名告警是 akshare 既有问题，已回退主库，不影响分析（与 O1/O2 一致）。
5. **proot 无 systemd**：容器重启后需 supervisor 自启——当前靠 setsid 常驻；若宿主重排队，需重新执行 supervisor 启动命令（无开机自启能力是沙箱固有限制）。

## 六、运维速查（alt）

```bash
# SSH 登录
sshpass -p 'july@altare' ssh -p 25887 root@se-sto04.tryaltare.ai

# 看守护进程
ps aux | grep -E 'alt-supervisor|streamlit|xray run|cron' | grep -v grep
tail -f /var/log/alt-supervisor.log /var/log/czsc_web.log

# 重启 Web（杀掉后 supervisor 20s 内拉起）
pkill -f 'streamlit run mystery'

# 手动分析
source /opt/stock/.stockrc; cd /opt/stock/czsc_mi
/opt/venv/bin/czsc-mi analyze --stock 000001 --quick

# 恢复节点公网（如需）
cd /opt/frp && mv frpc.toml.disabled frpc.toml
setsid /opt/frp/frpc -c /opt/frp/frpc.toml >/var/log/frpc.log 2>&1 &
```

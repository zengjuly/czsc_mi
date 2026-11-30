# W134 交付说明：新增 alt 服务器 + 四机网络拓扑

> 时间：2026-11-23 · 新增主机：alt（`se-sto04.tryaltare.ai` / 宿主公网 `13.63.157.138`）

## 一、alt 服务器画像（实测）

| 项 | 值 |
|---|---|
| SSH | `root@se-sto04.tryaltare.ai -p 25887`（密码认证） |
| 域名解析 | `se-sto04.tryaltare.ai → 13.63.157.138`（宿主公网 IP） |
| 系统 | Ubuntu 24.04.5 LTS（容器内 `/etc/os-release`） |
| 运行环境 | **proot 沙箱容器**（PID 1 = tini，非 systemd；容器内 IP `172.18.0.52`，宿主 `172.31.28.41`） |
| 资源 | 48 核 / 373 GiB 内存 / 985 GiB 磁盘（860G 空闲） |
| 公网端口 | **仅 25887（SSH）对外可达**；容器内其他端口（17220/50707/18080 等）从公网全部 closed |
| 能力限制 | 无 docker.sock、无 iptables、无 systemd、无 crontab；出网正常（GitHub/PyPI/acme.sh 均 200） |
| 进程守护 | 只能用 `setsid` + 自写 watchdog 脚本（systemd 装了但因非 PID 1 无法用） |

> ⚠️ alt 是"强算力、弱网络"节点：算力/内存极强，但没有自己的公网端口映射能力，任何对外服务都需借道 O1（frp 或反代）。

## 二、四机网络拓扑

```
                         公网
    ┌─────────────────────┼─────────────────────┐
    │                     │                     │
[O1 oracle-1]      [O2 oracle-2]          [alt 宿主]
137.131.49.89      129.146.81.231         13.63.157.138
固定 IPv4           固定 IPv4              │ 仅 25887→容器
    │                     │               [alt 容器 172.18.0.52]
    │ frps:7000           │               48核/373G proot 沙箱
    │ nginx:18601/18443   │               SSH root@:25887
    │                     │
    ├─frp→ zz:22(10022)   └─SQL over HTTP(18610) 供 O1
    ├─frp→ zz 各服务口
    └─Web 展示(18602)  ──SQL──► O2 DB(2.6G)
           │
        [zz zeng]  仅 IPv6 240e:3a3:…:be7f
        主力业务机 / submerge 订阅发布 / quartz 搜索
        SSH: ai_runner@o1:10022 (frp→zz:22)，另开 zz:10022 本机监听
```

### 四机对照表

| 主机 | 公网 | 系统/环境 | 角色 | SSH | 公网入口能力 |
|---|---|---|---|---|---|
| **O1** oracle-1 | 137.131.49.89 | Ubuntu 24.04 VM | frps 中心 + Web 展示 + 跳板 | `ubuntu@:22`（另 :1122） | 完整（多口映射） |
| **O2** oracle-2 | 129.146.81.231 | Ubuntu 26.04 VM | 数据库 + 分析 + 定时任务 + SQL 网关 | `ubuntu@:22` 密钥 | 完整（18601/443） |
| **zz** zeng | 仅 IPv6 | Ubuntu + docker | submerge 订阅 + 搜索 + 业务 | `ai_runner@o1:10022`（frp） | 经 O1 frp 映射 |
| **alt** new | 经宿主 13.63.157.138 | Ubuntu 24.04 **proot 容器** | 新增：高算力节点 | `root@:25887` 密码 | **仅 SSH 25887**，其余需借道 O1 |

### 端口与通道台账

| 通道 | 端点 | 用途 |
|---|---|---|
| O1 frps | 137.131.49.89:7000（token 认证，无 allowPorts 限制） | zz 全部服务 + 未来 alt 借道 |
| zz SSH 跳板 | O1:10022 → zz:22 | 登录 zz |
| zz 订阅 HTTPS | `https://zz...:18443/clash/sub.yaml?token=…` → 127.0.0.1:20860 | submerge 发布 |
| czsc-mi Web | `https://o1...:18601` → Streamlit 18602 | 用户入口 |
| SQL over HTTP | O2:18610 → nginx `/sql` | O1 瘦前端读 O2 库 |
| alt SSH | 宿主 25887 → 容器 22 | 唯一对外通道 |

## 三、与其他机的关系定位

- **alt 与 O1/O2/zz 的差异**：前三台是有独立公网 IP 的 VM；alt 是 NAT 后的 proot 容器，网络能力最弱。
- **适合 alt 的角色**：算力密集型任务（分析/扫描/计算），不适合做需要公网暴露的前端或代理节点——除非经 O1 frp/反代借道。
- **本次决策记录**：用户明确"节点暂不公网可达"→ 已移除 frpc，Reality 节点只作占位留在 zz 订阅中；公网暴露方案待定。

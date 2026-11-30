# W152 — 在 Nodaroo 上部署"Bless TLS 节点"可行性评估

> 日期：2026-11-24　｜　结论先行：**不可行（官方路径）；即便绕路 hack 也强烈不建议。**

---

## 〇、先澄清"Bless TLS 节点"指什么（关键前提）

调研后发现市面上有两个完全不同的"Bless"，且**都不存在你说的"TLS 节点"这种东西**，必须先对齐概念：

| 候选 | 是什么 | 能否"自建节点" |
|---|---|---|
| **Bless Network（bless.network）** | 去中心化 **AI 计算 / DePIN** 网络，节点程序叫 `b7s`，是 **libp2p P2P 节点**（worker / head），执行 "Bless Functions" | ✅ 可跑节点，但它是**计算节点**，不是代理节点；通信加密是 libp2p 内置（noise/TLS 传输），**没有"TLS 节点"这个配置项** |
| **BlessVPN（blessvpn.com）** | 商业 VPN 服务，自研协议，卖订阅给终端用户 | ❌ 只提供客户端，**不开放自建服务器/节点**，无节点程序可部署 |

**结论**：如果你指的是"Xray/VLESS/VMess 那种 TLS 代理节点"，那跟 Bless 无关——Bless Network 不做代理，BlessVPN 不让自建。如果你指的是 **Bless Network 的 b7s 计算节点**，下面按这个来评估（这也是唯一"可部署"的 Bless 节点）。

> ⚠️ 若你实际想部署的是某个**翻墙/代理 TLS 节点**（如 VLESS+TLS、VMess+TLS），请告诉我具体项目名——那类节点的要求（固定公网 IP、入站端口、SNI/证书）和本文结论不同。

---

## 一、Bless b7s 节点的部署要求（官方资料实测）

| 维度 | 要求 |
|---|---|
| 节点类型 | worker（干活的，需 BLS runtime）或 head（调度+REST API） |
| 官方部署方式 | **Docker**（唯一推荐），镜像 `ghcr.io/blessnetwork/b7s:0.6.6.patch3`；镜像内含 b7s + BLS runtime 全部依赖 |
| 原生部署 | `download.sh` **只装 `b7s` 一个二进制**（Linux amd64/arm64、macOS）；worker 节点**还须单独安装 BLS runtime**（`bls-runtime`，不在此脚本内） |
| 网络 | P2P 端口 **9527 入站可达**（`-p 9527:9527`）；head 还需 REST API 8080 与 dialback 地址/端口；连 boot node（TCP 9010） |
| 身份持久化 | 节点 Peer ID 来自私钥；**容器删了 key 就丢**，须挂 volume 到 `/app/keys` 或配 S3 备份 |
| 进程模型 | 常驻后台服务（`docker run -d`），必须**长期在线**才算贡献/奖励 |
| 系统依赖 | curl/wget、tar/gzip、find/xargs/sort 等基础工具；Go 编译（若源码构建） |

---

## 二、Nodaroo Python.generic 的能力边界（上一轮已核实）

- **不是 VPS**：无 root、无 Docker、无自定义 OS、无 systemd/cron；
- 只能跑面板列出的 Python.generic（Pterodactyl egg，镜像 `python:3.13` 系），**启动命令由面板注入**，一条前台进程；
- 端口由面板 allocation 分配，不能任意映射多个端口；
- 依赖靠 `pip install -r requirements.txt`（在容器用户目录 `.local`）；
- 有公网出网，但入站仅面板分配的单一端口，且**不保证固定公网 IP / dialback**；
- 极新服务商（2026-11 上线）、备份自理、idle 规则未公开。

---

## 三、逐项对照：为什么不可行

| b7s 要求 | Nodaroo 支持 | 判定 |
|---|---|---|
| Docker（官方唯一路径） | ❌ 明确无 Docker | **致命** |
| `/usr/local/bin` 装二进制 + 基础工具 | ❌ 无 root，不能写系统目录；python:slim 镜像缺 tar/gzip/curl 等 | ❌ |
| BLS runtime 原生另装 | ❌ 无 root、无系统级安装能力 | ❌ |
| 9527 入站 + dialback 地址/端口 | ⚠️ 面板单端口 allocation，IP 不保证固定，P2P dialback 难满足 | ❌/⚠️ |
| 私钥 volume 持久化到 `/app/keys` | ❌ 无 volume 挂载能力；容器重建 key 丢失=丢节点身份 | ❌ |
| 长期常驻在线 | ⚠️ idle 规则未公开，新服务商稳定性无保障 | ⚠️ |

**逐条结论**：官方唯一部署路径（Docker）在 Nodaroo 上直接被封死；原生路径需要 root 装二进制 + BLS runtime + 系统工具，Nodaroo 全都不给；P2P 节点最关键的 **9527 入站 dialback** 和 **key 持久化** 也无法满足。这条路没有任何一条官方式走得通。

---

## 四、唯一的"绕路"设想及其代价（不推荐）

理论上唯一可能：把 b7s 当成"Python 进程"塞进去——写一个 `app.py`，启动时用 `subprocess` 下载 b7s 二进制到容器可写目录、再拉 BLS runtime，用 `--runtime-path` 指向它；端口用面板分配的那个（改 `--port`/config，但 dialback 地址无法自定义成公网 IP）。

即使勉强跑起来，仍有**四个无解问题**：
1. **身份会丢**：容器重建后私钥没了，节点 ID 重置，白干；S3 备份方案需要 AWS 密钥（走面板 egg 变量不安全，且 Nodaroo 不保证 S3 出网）；
2. **P2P 不可达**：9527 入站/dialback 无法正确宣告，节点无法被对端回连，贡献度和奖励归零；
3. **违反 TOS**：面板类服务通常禁止跑非游戏/非声明用途的常驻 P2P 计算进程，有被封号风险；
4. **收益为负**：占用 6GB/2 核免费资源去跑 DePIN，奖励极不确定，还要承担 key 丢失和账号风险。

---

## 五、最终结论

1. **如果你说的是 BlessVPN**：根本没有可部署的服务端节点，结论是"无处可部署"。
2. **如果你说的是 Bless Network 的 b7s 计算节点**：Nodaroo 上**官方路径不可行**（无 Docker / 无 root / 无 volume / 无 dialback）；绕路 hack 在身份持久化、P2P 可达、TOS 合规上都有硬伤，**不建议投入**。
3. **正确的地方**：b7s 请部署在 VPS / 有 Docker 的机器（如你现有的 O1/O2，或任意云主机）。参考命令：
   ```
   docker run -d --name blessnetwork-node -p 9527:9527 \
     --env-file .env -v $PWD/node-data:/app/keys \
     ghcr.io/blessnetwork/b7s:0.6.6.patch3
   ```
4. **如果你其实想问的是"在 Nodaroo 上跑代理/TLS 节点"**：请明确具体项目名，我按代理节点要求（公网 IP、端口、证书/SNI）重新评估——但基于 Nodaroo"无 root、单进程、无任意端口映射"的底座，这类节点大概率同样不可行。

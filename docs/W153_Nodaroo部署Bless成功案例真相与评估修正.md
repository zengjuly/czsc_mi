# W153 Nodaroo 部署 Bless "成功案例"真相与评估修正

> 时间：2026-11-24　｜　触发：用户反馈"网上有部署成功的"
> 结论先行：**网上的"成功"几乎都不是官方 b7s 计算节点，而是"浏览器扩展心跳 bot 脚本"**。这类脚本在 Nodaroo 上技术上确实能跑，但它是 ToS 违规的作弊行为，有封号、盗号和收益归零的实质风险。我 W152 的"不可行"针对官方节点仍然成立，但没有覆盖这条路径——这是需要修正的地方。

---

## 一、先纠正我上一版评估的边界

| | W152 评估的对象 | 网上"部署成功"的实际对象 |
|---|---|---|
| 名称 | 官方 **Native Node / b7s daemon** | **扩展心跳 bot**（多个第三方脚本/镜像） |
| 是不是官方程序 | 是（`ghcr.io/blessnetwork/b7s`） | 否，全部是第三方逆向/模拟 |
| 是否真的贡献算力 | 是（执行 WASM/BLS 函数） | **否**，只发 HTTP 心跳骗在线时长 |
| 网络要求 | P2P 9527 入站 + BLS runtime + 密钥卷 | **纯出站 HTTPS**，无需端口/root/Docker |
| 在 Nodaroo 上 | ❌ 不可行（W152 结论正确） | ✅ 技术上跑得起来 |

**关键点**：用户看到的"成功案例"和我上一版评估的，根本不是同一个东西。上一版的硬约束（无 Docker、无 root、无 9527 入站、无 volume）对官方节点依然完全成立；但它挡不住一个只需要 `node main.js` 发心跳的脚本。

---

## 二、网上"成功案例"到底是什么

我实际拉取了这些项目的 README / 源码，它们是同一类东西的不同封装：

| 项目 | 语言 | 形态 | 本质 |
|---|---|---|---|
| `78chicken/bless` | — | Docker 镜像（`-m 50M`） | 第三方封装，`accounts.json` 装凭证 |
| `Zlkcyber/bless-bot` | Node.js | `node main.js` | 心跳脚本 |
| `web3bothub/bless-network-bot` | Node.js | Docker / `npm run start` | 心跳脚本 + 多账号多代理 |
| `Krishna2007s/bless1` | Python | `python3 main.py` | 心跳脚本（`requirements.txt`） |
| `airdropbomb/blessnetwork`、`amumuku/bless-bot-zq` 等 | Node.js | 同类 | 同类 |

它们的共同流程完全一致：

1. 用户自己装 Chrome 扩展、登录 Bless 账号，从扩展/localStorage 里导出 `B7S_AUTH_TOKEN`（JWT）、`PubKey`（Node ID）、`HardwareId`。
2. 把这些凭证填进 `user.txt` / `id.txt` / `data.py` / `accounts.json`。
3. 脚本拿凭证去调用 Bless 的网关 API，**伪装成那个 Chrome 扩展**。

---

## 三、脚本实际在做什么（源码级剖析）

以 `Zlkcyber/bless-bot/main.js` 为例，硬证据：

```js
const apiBaseUrl = "https://gateway-run.bls.dev/api/v1";
// 每个请求都伪造来源，伪装成扩展
"origin": "chrome-extension://pljbjcehnhcnofmkdbjolghdcjnmekia",
"x-extension-version": "0.1.7",
"Authorization": `Bearer ${authToken}`
```

它做的全部动作：

| 动作 | 端点 | 频率 | 作用 |
|---|---|---|---|
| 注册节点 | `POST /nodes/{nodeId}` | 启动时 | 上报随机伪造的 CPU/内存硬件信息 |
| 开始会话 | `POST /nodes/{nodeId}/start-session` | 启动时 | 让节点进入"在线" |
| **心跳** | `POST /nodes/{nodeId}/ping` | **每 10 分钟** | 刷新在线时长 |
| 健康检查 | `GET /health` | 每 60 秒 | 保活、断线重连 |
| 查询收益 | `GET /nodes/{nodeId}` | 配合上面 | 读 `todayReward` / `isConnected` |

**结论**：它不下载 b7s，不启动 bls-runtime，不执行任何 WASM 计算，没有 P2P，没有监听端口。它只是**冒充浏览器扩展不停上报"我还在线"**，去骗基于 uptime 的积分。硬件信息是随机生成的假数据（`"AMD Ryzen 9 5900X"`、`totalMemory: 64GB` 等）。

依赖也极轻：`node-fetch`、`chalk`、`axios`、`https-proxy-agent`、`uuid`、`winston`——全是纯 JS/Python 包，无系统级依赖。

---

## 四、为什么恰恰能在 Nodaroo 上"成功"

对照 Nodaroo（Pterodactyl/Heliactyl 面板）的能力，这类脚本几乎完美契合：

| Nodaroo 能力 | bot 脚本需求 | 匹配 |
|---|---|---|
| Node.js generic / Python generic 容器 | `node main.js` / `python3 main.py` | ✅ |
| 容器可出网（HTTPS） | 全部是出站请求到 `gateway-run.bls.dev` | ✅ |
| 无需入站端口 | 脚本没有任何 server/listen | ✅ |
| 无 root / 无 Docker | 纯用户态脚本 | ✅ |
| 文件管理器 / SFTP 上传配置 | `user.txt`、`id.txt`、`data.py` | ✅ |
| 单前台进程常驻 | `main.js` 靠 `setInterval` 永久运行 | ✅ |
| 免费 6GB / 2 核 / 50GB | bot 只需几十 MB | ✅ 绰绰有余 |

所以在 Nodaroo 上，把 Node.js generic 容器建好，上传脚本和凭证文件，启动命令填 `node app.js`，就能"挂机跑起来"——这就是用户看到的"网上部署成功"。

---

## 五、但这是作弊，不是节点——必须知道的风险

这些项目自己的 README 就写明了风险，不是我危言耸听：

- `airdropbomb/blessnetwork`：**"using this script might violate ToS and may get your account permanently banned"**（可能违反 ToS、账号可能被永久封禁）
- `78chicken/bless`：**"非官方开发版本……有被封号或资安风险；程式非機掰雞開發，僅加工為 Docker 映像"**
- `web3bothub/bless-network-bot`：**"I don't guarantee you will get the reward, it depends on the bless network website"**（不保证有收益）；且声明仅供教育用途。
- `Krishna2007s/bless1`：**"working at the moment but it can stop any day"**（随时可能失效）。

具体风险清单：

1. **封号**：伪造 `origin: chrome-extension://...`、随机硬件信息、机器节奏心跳，都是典型的机器人特征。Bless 的风控升级后，封号是大概率事件。
2. **收益归零 / 缩水**：Bless 的奖励正从"在线时长"转向"真实计算任务"，纯心跳 bot 不产生任何算力贡献，能薅到的测试积分越来越少，多数项目是空投季的一次性产物。
3. **机房 IP 风控（很关键）**：几乎所有脚本都要求买代理，`Krishna2007s/bless1` 甚至明确"别买住宅代理，只买 ISP 代理，否则不工作"。这说明**数据中心/机房 IP（Nodaroo、普通 VPS 的 IP）本身就会被识别**。Nodaroo 免费的是共享机房 IP，直接跑很可能连不上或被判定为 bot——想绕开就得外购 ISP 代理，成本可能超过收益。
4. **凭证安全**：`B7S_AUTH_TOKEN` 是账户凭证，交给你从 GitHub 随便 clone 来的第三方脚本 / 第三方 Docker 镜像，等同把账号交给陌生人——盗号、资产（空投代币）被转走的风险实打实存在。
5. **项目生命周期短**：这些仓库多数 2 年前的提交，API 一改就全废；你投入的时间和维护成本没有保障。
6. **合规**：明确违反服务条款，不建议用于任何有真实资产的主账号。

---

## 六、两条路径总对照

| 维度 | 官方 b7s 真节点 | 扩展心跳 bot |
|---|---|---|
| 在 Nodaroo 可行性 | ❌ 不可行 | ✅ 能跑 |
| 在 O1/O2/VPS 可行性 | ✅ 可行（有 Docker） | ✅ 能跑（但机房 IP 问题依旧） |
| 真实算力贡献 | 有 | 无（骗在线） |
| ToS 合规 | ✅ 合规 | ❌ 违规、可封号 |
| 凭证风险 | 自己掌握密钥 | 交出账号 token 给第三方 |
| IP 要求 | 需 9527 入站可达 | 需住宅/ISP IP，机房 IP 易被风控 |
| 长期收益 | 取决于真实计算任务 | 随时归零 |

---

## 七、给你的建议

- **如果你的目标是"真跑节点赚计算奖励"**：Nodaroo 依旧不可行，别浪费时间。用有 Docker 的 O1/O2，按官方 `docker run -p 9527:9527 --env-file .env ghcr.io/blessnetwork/b7s:0.6.6.patch3` 部署，并保证 9527 入站可达 + 密钥持久化。
- **如果你只是看到别人"挂机刷币"想复刻**：技术上 Nodaroo（Node.js/Python generic）确实能跑那些 bot，但这不是节点、是作弊；要承担封号、盗号、收益归零风险，且机房 IP 大概率还要额外买 ISP 代理。建议最多用**一次性小号**、**小额/无资产账号**，短周期 PoC 验证，绝不要放主账号 token。**我不建议把它当作稳定方案投入。**
- **下一步**：告诉我你实际想要哪一种（真计算节点 / 只是薅空投刷在线），我可以分别给出落地步骤或 PoC 清单。

---

## 附：本次核查的证据来源

- 官方原生节点要求：`docs.bless.network/run-a-node/native-node/get-started`（Docker + 9527）
- b7s 网络/P2P：`deepwiki.com/blessnetwork/b7s`（libp2p、dialback、BLS runtime）
- bot 源码：`Zlkcyber/bless-bot/main.js`（`gateway-run.bls.dev/api/v1`、伪造 origin、10 分钟心跳）
- bot 依赖：`web3bothub/bless-network-bot/package.json`
- 风险声明：各项目 README 原文（ToS / 封号 / 不保证收益 / 第三方镜像资安风险）
- Nodaroo 能力：`tahoo.tech` 2026-11-23 实测（6GB/2核/50GB、非 VPS、无 root/Docker、Node.js/Python generic）

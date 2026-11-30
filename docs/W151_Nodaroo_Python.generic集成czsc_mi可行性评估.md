# W151 — Nodaroo Python.generic 容器集成 czsc_mi 可行性评估

> 日期：2026-11-24　｜　评估对象：Nodaroo（free.nodaroo.com）的 Python.generic 服务器
> 结论先行：**可跑轻量分析任务，但不适合作为 czsc_mi 的独立部署节点；作为"轻量算力补充/备用分析端"需接受 4 个硬限制。**

---

## 一、Nodaroo 是什么（必须先厘清的定位）

Nodaroo 是 **2026 年 11 月才上线的游戏/应用面板托管**（Discord 登录，控制台基于开源 Heliactyl，即 Pterodactyl 系面板）。它的 Python.generic 就是 Pterodactyl 的标准 **generic-python egg**，本质是一个受面板管控的容器：

| 维度 | Nodaroo Python.generic 实际能力 |
|---|---|
| 免费档资源 | **6 GB RAM + 200% 共享 CPU（约 2 核）+ 50 GB 存储 + 1 个 server slot**，无订阅费 |
| 是否 VPS | ❌ **不是 VPS**：无 root、无自定义 OS、无 Docker，只能跑它列出的 Python/Node/游戏镜像 |
| 运行环境 | Python 3.7–3.13 可选（默认 3.13），镜像 `ghcr.io/ptero-eggs/yolks:python_3.x` |
| 部署方式 | 面板上传文件 / Git 仓库克隆；面板自带 file manager + console + **SFTP** |
| 依赖安装 | 启动时自动 `pip install --prefix .local -r requirements.txt`（egg 启动命令已内置） |
| 环境变量 | 面板 Startup 页可配 egg 变量（注入为容器内 `$ENV`），如 `PY_PACKAGES`、`GIT_ADDRESS`、`ACCESS_TOKEN` |
| 进程模型 | 面板启动一条**前台命令**并保持；停止发 `^C`（SIGINT）；崩溃/退出后面板视为 stopped，需面板或守护重启 |
| 出网 | 有公网出网（可调 Git/pypi），但**无分配的固定入站端口映射给任意服务**（游戏面板按 allocation 分配端口） |
| 数据安全 | 官方条款明确**备份是用户自己的责任**；服务商极新、idle/uptime 规则未公开 |

> 关键结论：它是"受面板托管的一条 Python 进程"，不是一台能随手装 cron、systemd、frp、nginx 的 Linux 机器。

---

## 二、czsc_mi 的部署硬约束（对照表）

czsc_mi 现状（来自 zz 真相源实测）：

- Python **≥3.10**；依赖 `pandas / pyyaml / openpyxl`，可选 `czsc(缠论) / streamlit / plotly / pypinyin / mootdx / baostock / duckdb / requests`；
- 数据库 `mystery_cache.db` **3.4 GB**（历史峰值备份 3.1 GB），全量数据目录 6.5 GB；
- 行情主通道 `TDX_API_URL=http://localhost:8080/api`，依赖本机 **tdx 隧道/本地 8080 服务**；
- 定时体系：`cron` + （ALT 上）`supervisor` 内联调度，任务含分钟 MACD（盘中每 30 分钟）、18:00 日报、17:30 行情同步、整点 mi_fav 同步；
- 通知：飞书 webhook（需出网）；Web：Streamlit 18601 + nginx 反代；配置：`.stockrc`、mi_fav token。

| czsc_mi 需求 | Nodaroo 支持度 | 说明 |
|---|---|---|
| Python 3.10+ / pip 依赖 | ✅ 支持 | 默认 3.13，requirements.txt 启动自动装；czsc 在此版本是否兼容需实测 |
| 数据库 3.4 GB 常驻 | ⚠️ 勉强 | 50 GB 存储够，但容器初始化灌 3.4 GB 需走 SFTP；**每次重建容器要重灌** |
| 本地 8080 tdx 隧道 | ❌ 不支持/需改造 | 面板不提供任意本地服务+端口映射给容器内另一进程；须改为**直连公网数据源**或把 8080 API 一起塞进同一条启动命令 |
| cron / supervisor 定时 | ❌ 原生不支持 | 面板只保持一条前台进程；定时任务要改成 **进程内循环调度**（`while True`+sleep 到时点）或外部 Nodaro Schedule Trigger/系统 cron 触发 |
| 飞书 webhook 出网 | ✅ 支持 | 有公网出网 |
| Streamlit Web + 反代 | ⚠️ 受限 | 可 `streamlit --server.port` 跑在分配端口，但无 nginx/自定义域名/HTTPS，且 Web 与该进程模型冲突（前台只能一条命令，需 `supervisord`/脚本兜住多进程） |
| `.stockrc`/token 保密 | ⚠️ 注意 | egg 变量对面板用户可见（非真密钥），敏感 token 应放文件并靠 SFTP 上传，不写 egg 变量 |
| 长期稳定 / 数据持久 | ⚠️ 风险 | 极新服务商、备份自理、idle 规则不明；容器重建=重灌 3.4 GB 库 |

---

## 三、三种集成方案与推荐度

### 方案 A：全功能独立节点（复刻 O2/ALT）— ❌ 不推荐
把 czsc_mi 整套（Web + cron + 隧道 + DB）搬上去。**不可行**：无 root/无 systemd/cron、无任意端口映射、单前台进程模型与多服务冲突。改造量接近重写部署体系，收益低。

### 方案 B：轻量分析端（只跑扫描/日报计算）— ✅ 推荐做最小验证
容器内只保留命令行能力：`czsc-mi scan`/`daily`/MACD 计算，数据源改为**直连公网可达的源**（baostock / mootdx 直连 / 自建公网 API），定时用**进程内调度循环**替代 cron，结果和飞书通知走出网。DB 只放必要的小库（或按需拉取），不常驻 3.4 GB 全库。

- 启动命令示例（Startup）：
  ```
  if [ -f requirements.txt ]; then pip install -U --prefix .local -r requirements.txt; fi
  export PATH=.local/bin:$PATH
  exec python -u runner.py     # runner.py 内 while True 按时点触发 scan/MACD
  ```
- 优点：命中免费档 6GB/2 核，改造可控；
- 代价：失去本地 tdx 隧道低延迟数据源，需评估公网源稳定性与限流（ALT 已吃过限流亏）。

### 方案 C：算力补充 worker（无状态计算）— ⭕ 可行但需拆分改造
把重计算（如全市场扫描/缠论计算）拆成无状态任务，通过外部调度（系统 cron + `nodaro workflows run` 之类 API，或 HTTP webhook）触发，结果回传 O1/O2。czsc_mi 当前是单体 CLI，需要额外开发任务队列/回传通道，**成本较高**，除非有明确算力缺口否则不划算。

---

## 四、落地前必须验证的 5 个问题（最小 PoC 清单）

1. **Python 版本兼容**：默认 3.13 下 `czsc>=1.0.2,<2.0`、`mootdx`、`duckdb` 能否装上并 import（czsc 对高版本 Python 的兼容性是首要风险）；
2. **数据源可达**：从容器内直连 baostock / mootdx / 公网 API 是否稳定、是否限流；
3. **定时替代**：`while True` 进程内调度在面板"单前台进程 + SIGINT 停止"模型下是否稳定，重启后面板是否自动拉起；
4. **持久化**：容器重建后 50GB 存储是否保留、SFTP 上传 3.4GB 库的可行性与耗时；
5. **保密与备份**：token 走文件 + SFTP，定期把结果/库另备份到自有存储（官方不负责备份）。

---

## 五、最终建议

- **不要把 Nodaroo 当成第 5 台服务器复刻全栈**（方案 A 不可行）。
- 若目标是"多一个便宜的分析/告警端"，走 **方案 B**：轻量分析端 + 直连公网数据源 + 进程内定时 + 结果飞书；先按第四节做 5 项 PoC，全部通过再投入。
- 若只是想要**定时触发**能力，更简单的是用 Nodaro 自带的 **Schedule Trigger / CLI cron**（`nodaro workflows run ...`），把 czsc_mi 当作被触发的任务，而不是常驻服务——这条路径不需要在容器里搭 cron。
- 风险提示：服务商 2026-11 才上线、备份自理、idle 规则未公开，**不适合放唯一真相源数据**；真相源继续留在 zz/O1。

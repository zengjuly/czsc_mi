# W202 全栈 Rust 重构 M3d —— 灰度切流方案与 O3 隔离验证交付说明

## 一、结论

M3d 已在 O3 隔离工作区完成并推送 GitHub `rust_main`（commit `ec335da`，`acaee7d..ec335da`）。
本步**产出 O2 生产可直接使用的灰度切流部署配置**，并在 O3 用真实主库完成隔离验证。
**未真正切流、未下线 Streamlit**——按 `deploy/CUTOVER.md` 在 O2 人工分阶段执行。
本地 / O3 / 远端三处 HEAD 一致、工作区干净。

> 至此 Rust 全栈重构 M1→M3d 全部里程碑完成。Rust 与 Python 长期共存，切流决策权保留在你手上。

## 二、架构探查（切流方案的事实基础）

| 项 | O3（开发验证） | O2（生产切流目标） |
|---|---|---|
| HTTPS 入口 | **:443** → Streamlit `:18601` | **:18601 ssl** → Streamlit `:18602` |
| sql_server | 无常驻，验证时临时起 | **常驻** `czsc-sql.service :18610`（IP 白名单 + token） |
| token 来源 | 无 | `/home/ubuntu/.config/czsc_mi/sql_server.env`（Rust 复用同一份） |
| `/reports/` | 443 静态 | 18601 静态（报告下载，保留给 nginx） |
| `/sql` | 无 | 18601 → 18610（O1 前端依赖，保留） |
| Streamlit unit | 手动进程 | `czsc-mi-web.service`（systemd，保留） |

关键结论：O2 已有常驻 sql_server，Rust Web 可直接复用读写通道，**无需新增前置依赖**。

## 三、交付的部署配置（`rust/deploy/`）

| 文件 | 作用 |
|---|---|
| `systemd/mystery-rust.service` | Rust Web 独立 unit：端口 18620、写操作默认关闭、复用 `czsc-sql.service` 通道与 token、`XDG_RUNTIME_DIR` 注入 |
| `nginx/gray-independent.conf` | 方案 A 独立入口灰度：18621 ssl，**完全不碰现有 18601** |
| `nginx/gray-weighted.conf` | 方案 B upstream 权重灰度：Streamlit:Rust 从 100:1 逐步到 0:100 |
| `CUTOVER.md` | 切流操作手册：前置核对 / 4 阶段灰度 / G1–G4 决策门 / 秒级回滚 |
| `systemd/README.md`、`nginx/README.md` | 安装、灰度、回滚的具体命令 |

**铁律**：Streamlit 全程存活；灰度期只读（`MYSTERY_WRITE_ENABLED=0`）；`/sql`、`/reports/` 保留给 nginx/Python；不删任何 Python 文件。

## 四、灰度路径（两种方案，先 A 后 B）

- **方案 A（独立入口，最安全）**：新增 18621 独立 server 块，内部访问验证 5 个 Tab。回滚=删软链 + reload，用户零影响。
- **方案 B（权重放量）**：把现有 `location /` 的 `proxy_pass` 改指 upstream `czsc_web`，逐步调权重：100:1 → 90:10 → 50:50 → 0:100。回滚=权重归零 + reload，秒级。

决策门：G1 数据对拍一致 → G2 1% 灰度 24h 无错 → G3 写操作台账与 Python 一致 → G4 全量 1–2 周稳定后可下线 Streamlit。

## 五、O3 隔离验证结果（真实主库）

| 验证项 | 结果 |
|---|---|
| health | `status=ok`、`sql_enabled=true`、`write_enabled=false` |
| 6 个只读 API | 全 **200**：indices 304KB、sectors 81KB、scan/watch/task 真实数据 |
| 前端 | index 200、wasm 668KB（M3c 任务面板后从 561K 增长） |
| 写操作保护 | 默认只读下 `POST /api/task/start` → **403** |
| nginx 灰度配置 | `nginx -t` 语法通过（隔离配置，用 O3 证书验证，未动现有站点） |
| **生产库指纹** | 验证前后 `17fd4b376c41818d`、count=7，**完全一致（零写入）** |
| 现有 Streamlit | HTTPS 200，全程未停 |

测试服务、端口（18611/18620/18621）、临时文件均已清理。

## 六、提交状态

commit **`ec335da`** 已推送 `git@github.com:zengjuly/czsc_mi.git` 的 `rust_main`（`acaee7d..ec335da`），本地/O3/远端三处一致、工作区干净。

## 七、完整里程碑回顾

| 里程碑 | commit | 内容 |
|---|---|---|
| M1 | `8e017af` 起 | workspace + Leptos WASM + Axum 最小服务 |
| M2a | `a8a9649` | 指标层 45 列 pandas 金标对齐（双 Kahan） |
| M2b | `bf200d1` | 评分链迁移，三股终态对齐 |
| M2c | `dd82091` | 展示型规则，round 语义对齐 |
| M3 | `56b6620` | 真实数据看板（SQL-over-HTTP） |
| M3b | `8edf4b0` | 只读展示 view 迁移 + 多 Tab 前端 |
| M3c | `acaee7d` | 后台任务编排（启动/停止/台账） |
| **M3d** | **`ec335da`** | **灰度切流部署配置 + O3 隔离验证** |

## 八、下一步（需你决策）

Rust 全栈重构的代码与部署配置已全部就绪。真正上线需要你在 O2 按 `deploy/CUTOVER.md` 人工分阶段执行切流（这步涉及生产流量，未获明确指令不会自动执行）。若希望我继续，可：

1. 协助在 O2 部署并启动 `mystery-rust.service`（灰度端口 18620，只读）；
2. 配置方案 A 独立入口（18621），做真实用户入口的数据对拍；
3. 或先迁剩余 cron services（数据同步/日报/通知），再统一切流。

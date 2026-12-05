# W524 数据层全量 Rust 化 · 可行性评估与决策报告

## 一、背景与目标
用户要求「确认全部入口切 Rust 后删除 Python 实现」。经侦察，业务功能层（扫描/报告/通知/观测/watchlist）已在 W516–W520 全切 Rust。剩余 Python 全部集中在**数据基础设施层**。本报告逐项评估其 Rust 化可行性，给出删除边界。

## 二、入口全景与当前状态

### ✅ 已切 Rust
| 层 | 入口 | 状态 |
|---|---|---|
| 业务 | launch_scan / 板块扫描 / 报告 / 飞书通知 / 观测 / watchlist | W516–W520 全切，生产实测 engine=native-rust |
| 数据通道 | SQL-over-HTTP 网关（18610） | **W521 本轮已切**：11/11 op 对拍零差异，Python 进程下线 |

### ❌ 仍走 Python（数据基础设施层）
| 类别 | 入口 | 外部依赖 | Rust 侧现状 |
|---|---|---|---|
| rebuild × 8 | 指数/证券列表/板块/日K/周K/月K/30m/财务估值 | tdx-api(8080 HTTP)、Financial-API(duckdb)、Fuyao、ths | 无采集模块；`native_tdx.rs` 仅做板块导入 |
| cron × 11 | 日报飞书/每日重建/估值同步/股本同步/分钟MACD/观测心跳/mifav/元数据/60m/指数同步/marketdb | Financial-API(duckdb)、tdx-api、Fuyao、czsc-mi CLI | 仅 `cron.rs` 做任务管理，无执行逻辑 |
| 行情服务 | czsc-mi-tdxapi.service（8080） | 通达信协议容器 | Python 独立服务 |
| 同步钩子 | maybe_trigger_mifav | O2 实例 | 触发 Python CLI |

## 三、可行性关键判断

### 有利因素
1. **行情源是本地 HTTP API**：`tdx_api.py` 走 `http://localhost:8080/api`（REST），`price×1000` 还原。Rust 可直接 HTTP 调用，**无需重写通达信协议**。
2. **SQL 通道已 Rust 化**（W521）：Rust 侧读写主库已打通。
3. `rebuild_meta_from_marketdb.py` 只读 duckdb（138 行），逻辑简单可用 Rust + duckdb-rs 或 HTTP 化。

### 阻碍因素（决定"全量"边界）
1. **Financial-API 是独立项目**（`/home/ubuntu/stock/Financial-API`），含 Fuyao 脚本、market.duckdb、marketdb CLI（auto-sync）。这些**不在 czsc_mi 仓库内**，Rust 侧无从"替换"——它们是外部数据源服务，本就该独立存在。
2. **czsc-mi-tdxapi.service（8080）是行情服务本身**，即使 czsc_mi 全 Rust，也需要一个进程提供通达信行情；这个服务的实现（协议解析）在 Python 侧，Rust 化等于重写通达信数据容器。
3. **11 个 cron 脚本多为"编排脚本"**：内部串 `czsc-mi sync-shares / audit / sync-turnover`、`feishu_notify.py`、Fuyao 等。要删 Python，需先把这些子命令全部 Rust 化，再把编排层 Rust 化——是两级工程。
4. 8 类 rebuild 中 **financial（财务估值）依赖 Fuyao/东方财富数据源**，min30 依赖分钟线源，都有各自的数据抓取逻辑。

## 四、结论与建议边界

**"全量删除 Python"在当前架构下不可行**——因为外部数据源服务（Financial-API、tdx-api 容器）本身就是 Python 生态的一部分，且不在 czsc_mi 仓库内。强行删除会让数据采集中断。

**可行的分阶段边界**：
- **阶段一（本轮已完成）**：业务层 + SQL 网关全 Rust。删除 czsc_mi 仓库内**已被 Rust 取代且无活跃调用的业务模块**（streaming_scan / scan_notify / 报告生成等）——但需逐模块确认无 cron/rebuild 引用。
- **阶段二（可评估）**：rebuild 8 类中，走 tdx-api HTTP 的（indexes/daily/weekly/monthly）可 Rust 化；走 duckdb/Fuyao 的（stocks/sectors/financial）需先确认数据源 HTTP 化。
- **阶段三（不建议）**：替换 Financial-API / tdx-api 容器本身——这是独立项目/外部服务，超出 czsc_mi Rust 化范畴。

## 五、关键验证：业务模块不可直接删
扫描 `streaming_scan / scan_notify / wave3_scan / yearline_wave_scan` 的引用发现：这些"被 Rust 取代"的模块**仍被 Python `scan.py` / `cli.py` 内部引用**，而 `scan.py` 正是 cron 日报链路（`daily_feishu.sh → daily_report.sh / daily_pipeline.sh`）依赖的。

结论：**只有在 cron 日报链路也切到 Rust 后，这些业务 Python 模块才能安全删除**。当前直接删会打断仍走 Python 的日报链路。这解释了为什么"删 Python"必须与"cron 全切"同步推进，不能分步单独做。

## 六、本轮已交付
- W521：SQL 网关 Rust 化（生产已切，Python 进程下线）。
- 本报告：明确剩余 Python 入口的边界与不可删除的理由。

## 七、下一步（待用户确认）
1. 是否执行阶段一：清理 czsc_mi 中已被 Rust 取代的**业务模块**（需先做引用扫描确认安全）。
2. 是否启动阶段二：逐类 Rust 化 rebuild（先从 tdx-api HTTP 类开始）。

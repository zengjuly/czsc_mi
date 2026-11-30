# W98 · Excel 报告随扫描同步生成

**版本**：v0.10.55 ｜ **提交**：`832932c`（已推送 `origin/main`，本地领先 0）
**诉求**：Excel 报告同步生成，不要等下载时再补齐生成（用户重复强调两遍）

---

## 一、问题定位：两条扫描链路行为不一致

| 扫描入口 | 改造前 | 报告生成时机 |
|---|---|---|
| cron 定时任务 `scan --watchlist --report` | CLI 走 `_write_scan_report` | ✅ 扫描后同步落盘正式日报 |
| CLI 手动 `--report` / `--as-of` 回放 | 同上 | ✅ 同步落盘（回放独立命名） |
| **Web「🚀 后台扫描全部股票/自选股」** | `scan_launcher` 拼的 argv 是 `scan --resume --bg-task-id xxx --market`，**没有 `--report`** | ❌ 只落库 scan_results；用户在页面点「下载 Excel」时才 `scan_results_of(job_id)` 回读完整 payload + `_enrich_scan_rows` 逐只补详情 + `excel_bytes()` 现场生成（W96 为省内存改成 slim 投影，故下载必须回读） |
| Web「开始前台扫描」/ 共振池页 | 无 job_id | 现场生成（保留回退，量小即时） |

**根因**：Web 后台扫描的启动命令没带 `--report`，报告生成被推迟到用户下载时，触发一次全量回读与逐只补详情——既是体验痛点，也在下载瞬间拉高 Web 内存。

---

## 二、改造方案（零 schema 改动）

核心：**让后台扫描在独立 CLI 进程里、扫描完成的当下就把 Excel 落盘；Web 下载直接读现成文件**。

| 文件 | 改动 |
|---|---|
| `services/scan_launcher.py` | `build_scan_argv()` 给 Web 后台扫描 argv 追加 `--report` |
| `apps/cli.py` | `_write_scan_report(results, args, job_id=None)`：传 job_id 时用 `扫描报告_job{jid}_{date}.xlsx/.html` **独立命名**；`_cmd_scan_body` 在 `args.report` 时把 `job_holder[0]` 透传 |
| `apps/web/views/scan.py` | 新增 `_report_path_of(job_id)`（按约定名 glob、取最新）；`_render_excel_download` 优先读已落盘文件供下载，未找到才回退原按需生成 |

**为什么不覆盖正式日报**：cron 的 `每日股票分析报告_YYYYMMDD.xlsx` 被飞书下载链接与 git push 管线硬依赖（`daily_report.sh` 按该文件名拼 URL）。若 Web 后台 market 扫描也写这个名字，同一天会互相覆盖，破坏日报链路。因此按 job_id 独立命名。

**零回归契约**：
- 不传 job_id 时（cron / 手动 / 回放），文件名与行为与改造前完全一致；
- 下载按钮找不到落盘文件时（历史 job / 回放 / 前台扫描 / 共振池 / cron），回退原按需生成，功能不丢；
- 零数据库 schema 改动（靠文件名约定 + glob，不用加列/迁移）。

---

## 三、端到端验证

### 真实生产库（job 115 的 300 条完整 payload）

| 检查 | 结果 |
|---|---|
| job 版本落盘 | `扫描报告_job115_20261117.xlsx` ✅ |
| 当日正式日报是否被覆盖 | 无（临时目录中 `每日股票分析报告_*` 为空）✅ |
| 工作表 | `汇总报告 / 各大指数 / 行业板块 / 三振诊断`（4 表齐全） |
| Web `_report_path_of(115)` | 找到该文件 ✅ |
| 历史 job 查找 | 返回 None（触发回退）✅ |
| 无 job_id 版本 | 仍写固定名 `每日股票分析报告_20261117.xlsx`（零回归）✅ |
| launcher 真实 argv | `['czsc-mi','scan','--resume','--bg-task-id','testid1234','--market','--report']` ✅ |

### 真实 CLI 扫描流程（`scan --watchlist --report --limit 5 --no-persist`）

- exit 0，扫描完成即落盘 `每日股票分析报告_20261117.xlsx`（32KB）+ 同名 html
- `W98_CLI_VERIFY_OK`

### 测试

| 项 | 结果 |
|---|---|
| W98 专项 + launcher/excel/report 相关 | **36 passed** |
| 全量非集成回归 | `PYTEST_EXIT=0` |
| 集成冒烟 | `13 passed / 6 skipped` |
| Web 重启 | `active`；`/healthz` 首次即 200；`/`、`/system`、`/scan` 均 200；journal 无异常 |

---

## 四、效果与边界

**效果**：Web 后台扫描（全市场 5579 只 / 全自选）结束时，独立 CLI 进程立即生成带 job 编号的 Excel（含汇总/指数/板块/三振诊断），Web 下载按钮点下即读现成文件——**不再现场回读 payload、不再逐只补详情**，下载零等待、Web 内存零抖动。

**边界**：
- Web 前台快速扫描（默认 100 只）与「系统状态」页真三振池：仍走按需生成回退（无 job_id 或未落盘），量小、即时，属预期行为。
- 落盘失败（磁盘满等）不影响扫描本身：Web 读文件异常会自动回退现场生成。
- 报告路径靠文件名约定，未写 DB 列；若日后需要按报告内容检索，再加 `scan_jobs.report_path` 列与迁移。

---

## 五、提交与上线

`832932c`（W98 · v0.10.55）已 push `origin/main`，`ahead=0`；Web 已重启验证。本轮未跑全市场扫描（避免资源占用与覆盖风险），验证均基于生产库既有数据与小样本 CLI 流程。

如需我把「前台扫描」也改为同步落盘、或给报告加 DB 路径列，告诉我即可。

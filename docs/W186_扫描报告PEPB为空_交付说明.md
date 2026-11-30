# W186 扫描报告详情 PE/PB 为空 · 交付说明

## 一、问题

用户反馈：**扫描报告详情中的 PE/PB 依然为空**。此前多次改动只动了展示层
（`html_report.py` / `excel_report.py` 早有 `fin.get("PE")` / `fin.get("PB")` 的取数），
但始终为空——说明根因在数据源头，不在展示。

## 二、根因（三层叠加）

追查"数据源 → 存储 → 展示"整条链路：

| 环节 | 实际情况 |
|---|---|
| 数据源 | `ths.get_financial()` 实测可取到值（`600872.SH` → pe=19.02, pb=2.57），`valuations-snapshot` 正常 |
| 存储 | O3 线上 `stock_financial_data` **仅 3 行**有 PE/PB，250 只自选股其余全缺；**无任何批量财务同步任务** |
| 扫描链 | W36 把扫描链 `fill_financial=False`（禁在线补财务以保性能），只读本地库 → 库里没有 → PE/PB 空 |
| 补齐条件 | 即使交互路径 `fill_financial=True`，原触发条件仅 `not fin.get('roe')`——库内有 roe 但 PE/PB 为 NULL 时也**不会补** |

结论：**数据源没坏，是"库里没数据 + 扫描链禁止补 + 补齐条件过窄"三者叠加**。
用户选择"放开扫描链在线补财务"方案修复。

## 三、改动清单（`4c8f80f..01c7eb9`）

| 文件 | 改动 |
|---|---|
| `mystery/services/scan.py` | 批量预取、线程池 worker 两处 `fill_financial=False` → `True` |
| `mystery/apps/cli.py` | `daily` 批量路径 `fill_financial=False` → `True` |
| `mystery/services/analyze.py` | 补齐触发条件扩展为"缺 roe **或** PE **或** PB"；补齐改**合并**而非整字典替换，在线缺项不洗掉库内 `net_profit`/`eps_ttm`/旧 roe 等字段；回填仍走 `set_financial` 列级 COALESCE |
| `tests/test_w186_scan_financial_fill.py`（新） | 5 项：缺 PE 触发、合并不洗字段、W36 契约保留、scan/cli 调用点断言 |

**W36 契约保留**：`build_market_context(fill_financial=False)` 仍绝不外呼（测试验证），
本次只改调用点传参，不改参数语义。

**性能可控**：库内财务齐全的票即使 `fill_financial=True` 也不外呼（已验证 calls=0）；
在线补齐只发生在首次缺财务的票，补齐即回填库，后续不再外呼——开销一次性。

## 四、验证

- 新增 5 项 + 相关回归（W36/W185/W94/W183/W184/kline_repo）共 **62 项全通过**；编译通过。
- **端到端真实验证（O3）**：
  - 选库内无财务记录的 `600872.SH`（中炬高新），跑前库查询为空；
  - 执行 `czsc-mi daily --symbols 600872.SH`；
  - 跑后库内自动补齐：`PE=19.020565, PB=2.568069, roe=6.24, 报告期=2026-3`；
  - 打开生成的 `每日股票分析报告_20261127.xlsx` 汇总表：
    `PE[22]='19.020565'`、`PB[23]='2.568069'`、`财务.ROE='6.24'`、`财务.报告期='2026-3'` —— 全部非空。

## 五、部署

代码提交推送：`4c8f80f..01c7eb9`（main）。

三个改动文件（analyze.py / scan.py / cli.py）已逐文件部署到 **四机**
（O2/O3/ZZ/ALT），md5 全部一致：`analyze=a4e6f53c…`、`scan=789c22ec…`、`cli=f2c78cb6…`。
编译通过。

## 六、后续说明

- 首次扫描时，库内缺财务的票会在线补齐并回填；之后命中本地库，恢复无外呼。
- 本次按用户选择采用"放开扫描链在线补财务"，未新增批量同步 cron。
  若后续希望 250 只自选股一次性预填估值（避免首次扫描的分散外呼），
  可再加每日批量估值同步任务（W185b 式的预取链），届时再评估。

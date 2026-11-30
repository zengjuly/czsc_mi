# W92 交付说明：网页 / Excel 补齐「大盘指数」与「行业板块」分析

> 生产环境 `o1.zzhappyxiaowu.dpdns.org:10022` · 项目 `/home/ai/ai_runner/stock/czsc_mi`
> 版本 `v0.10.50`（W92）· 纯展示层修复，不启动任何全量扫描。

---

## 一、你反馈的两个现象

| 你的原话 | 落地 |
|---|---|
| 「网页分析结果中大盘指数分析内容都是空的，没有板块的分析」 | 结果页新增「📊 各大指数研判」「🏭 行业板块研判」两个完整区块；个股大表剔除指数行，不再出现上百列空白 |
| 「excel报告中没有大盘指数和板块的分析」 | Web 下载的 Excel 追加「各大指数」「行业板块」两个工作表；CLI 日报补齐缺失的「各大指数」工作表 |

---

## 二、诊断：数据没丢，丢的是展示链路

先核对生产库，排除「扫描没算」的可能：

```
job 111（2026-11-13 全量，W89 流式）：共 5587 行，指数行 8
000001.SH 上证指数  index_analysis.has_data=True close=3634.35
                    above_year=False candle_daily=多方炮(11-11·多)、看涨吞没(11-04·多)…
```

8 大指数的 `index_analysis` **完整含**收盘 / 年线 / MA / 日K / 周K / 吸筹结论。生产日报实测：

```
每日股票分析报告_20261110~20261113.xlsx
  → sheets = ['汇总报告', '行业板块']     ← 四份都缺「各大指数」
```

| # | 现象 | 真实根因 |
|---|---|---|
| 1 | 网页里指数「分析内容都是空的」 | W84 把 8 大指数以 `is_index=True` 并入 `scan_results`，Web 把指数行当成个股塞进 **130+ 列个股大表**：除「指数研判 / 主力吸筹 / 吸筹阶段」外上百列全空；W90 起名称还是详情链接，点进个股详情页 `analyze_one_stock('000001.SH')` 取不到个股 K 线 → 一片空白。**没有独立、可读的指数研判区块** |
| 2 | 网页里没有板块分析 | W89 阶段② 明确把板块研判写进 JSONL 分片 `scan_shards/<job>/02_sector_*.jsonl`、「不进 `scan_results`」，Web 结果页从不读分片。板块只存在于「板块钻取」单板块页和日报里 |
| 3 | Web 下载 Excel 无指数/板块 | `_render_excel_download` → `excel_bytes(enriched)` 只调 `_build_buffer` 生成**单个「汇总报告」** sheet。追加两个工作表的逻辑在 `write_excel(..., major_indexes=, focus_sectors=)`，Web 从未传这两个参数；指数行还被 `_enrich_scan_rows` 当成个股补详情 |
| 4 | CLI 日报缺「各大指数」 | `_write_scan_report` 的 `major_indexes = [r for r in results if r.get("is_index")]`。cron 走 `scan --watchlist --report`（自选扫描 `scan_type=watchlist`），W84 只在 `market/full` 口径并入指数 → 恒为空列表 → 不生成指数表。此外**即便有指数行**，传的是 `_index_result(d)` 包装形态（研判字段藏在 `index_analysis` 子字典），报告层读 `close/above_year/candle_daily` 全是 `None` → 整张表空值。板块表有，因为 `analyze_focus_sectors` 独立现算 |

**结论**：四类问题同属「指数/板块对象与个股结果表混用一条展示链路」，扫描逻辑、评分、信号、三浪结论均未受影响。

---

## 三、修复内容（纯展示层）

### 1. `mystery/apps/reports/excel_report.py`

- 新增 `index_payloads(rows)`：把 `_index_result` 包装行解包成 `analyze_major_indexes` 裸 dict；裸 dict 原样保留。消除「有指数行但整表空值」。
- 把「各大指数」「行业板块」两个 sheet 的写入逻辑抽成 **`_fill_index_sheet(ws, ...)` / `_fill_sector_sheet(ws, ...)`**（ws 级，不负责开关工作簿），`_append_*_sheet(path)` 保留为落盘 wrapper。
- `excel_bytes(results, *, major_indexes=None, focus_sectors=None)`：非空时在**内存 workbook** 上追加两个 sheet，与 CLI 日报共用同一套填充函数（不落临时文件）。两个参数都为空时行为与 W91 完全一致（W90 契约零回归）。
- 指数表同样 `freeze_panes="B2"`（冻结名称列），与汇总表一致。

### 2. `mystery/apps/cli.py::_write_scan_report`

- `major_indexes = index_payloads([...is_index 行...])`；为空时**回退 `analyze_major_indexes(AnalysisService(cfg).market)` 现算**，与 `_cmd_daily` 同口径。
- 保证日报 Excel/HTML 无论全量 / 自选 / 板块扫描都带「各大指数」区块；`analyze_focus_sectors` 板块区块保持不变。

### 3. `mystery/apps/web/views/scan.py`

新增纯函数（可单测、零 IO）：

| 函数 | 职责 |
|---|---|
| `split_scan_rows(rows)` | 分离 `is_index` 指数行与个股行 |
| `market_index_view(indexes)` | 指数研判摊开成 12 列完整表（收盘/5日/20日/年线/MA/日K/周K/吸筹/结论） |
| `market_sector_view(sectors)` | 板块研判摊开成 14 列（复用 W87 `sector_drilldown_view`） |
| `_sector_cache_key(opts)` | 把板块配置（含手动多选 list）拍平成可哈希 key |
| `_market_context_cached(...)` | `@st.cache_data(ttl=600)` 现算 `analyze_major_indexes` + `analyze_focus_sectors`，异常硬隔离 |
| `_render_market_overview(rows, key)` | 渲染两个完整区块 + 可展开的「板块强相关个股明细」（复用 W87 `related_stock_rows`） |

页面接入：

- `view_scan()` 两处结果表（历史 job / 前台扫描）**先渲染区块**，再把 `stock_rows` 交给个股大表 → 指数空行消失。
- 指数优先用**本次 job 已落库的快照**（与所选任务一致），信号过滤后无指数行时用缓存现算兜底。
- `_render_excel_download(rows, key, market_ctx=...)`：只对个股补详情；把指数/板块传给 `excel_bytes`；下载按钮下方文案改为「汇总报告 + 各大指数 + 行业板块 + 每只个股详情」。
- 未传上下文的入口（如「真三振池」页）自行取缓存，保证任何 Web Excel 都带大盘/板块。
- **W90 契约完全不动**：`_scan_table_data` / `_name_link_rows` / `_scan_table_column_config` 零改动。

### 4. 版本与测试

- `pyproject.toml`：`0.10.49` → `0.10.50`。
- 新增 `tests/test_w92_market_overview.py`（9 例）：解包、Web Excel 三表及内容非空、`write_excel` 与 `excel_bytes` 同表内容一致、默认单表零回归、行分离与展示行字段、`cache_data` key 可哈希、W90 列配置不回归、CLI 日报回退现算与包装行解包。

---

## 四、架构约束（明确没动什么）

- **不改**评分、信号、`RULE_VER`、三浪结论、缓存键、数据库表结构 —— 全部是展示层读取与渲染。
- **不改** W89 流式扫描四阶段与分片落盘逻辑；板块仍不进 `scan_results`（不污染个股池语义）。
- **不改** W84 指数 `is_index` 落库口径，历史 job 依然可读。
- **不改** W90 名称链接 / 冻结列 / 「名称在前」列序。
- Web 取数走 10 分钟缓存，指数/板块研判失败只记 warning 或提示，绝不阻塞个股结果。
- **未启动**任何全量扫描；未改动 cron / systemd unit / 后台任务命令。

---

## 五、验证与当前状态

| 项目 | 结果 |
|---|---|
| W92 专项 `tests/test_w92_market_overview.py` | ✅ **9 passed** |
| 全量非集成回归 `pytest -m "not integration"` | ✅ **exit 0**（含 W84/W85/W86/W87/W90/W91 全部既有用例；输出仅有既有 pandas SQLAlchemy / fork Deprecation 警告） |
| 集成冒烟 | ⏸ 服务器失联，未执行 |
| 生产端到端（Web Excel 三表 / 日报三表 / 页面区块） | ⏸ 服务器失联，未执行 |
| `git commit` / `git push` / Web 重启 / `healthz` | ⏸ 服务器失联，未执行 |

**当前状态说明（重要）**

- 代码改动**已写入服务器工作区** `/home/ai/ai_runner/stock/czsc_mi`，`git status` 为 4 个修改 + 1 个新增测试，**尚未提交、尚未推送、Web 服务未重启**（生产仍在跑 W91 版本）。
- 专项与全量回归是在服务器上真实跑过并通过的；随后服务器对外通道整体失联：`10022 / 18601 / 80 / 443` 全部 `Connection refused`（与 11-11 / 11-12 曾出现的失联同型，与本次纯展示层改动无关 —— 未重启服务、未触发扫描、未改 systemd/cron）。
- 已备好「恢复后一键执行」脚本（集成冒烟 → 生产端到端 → AppTest 页面 smoke → 提交推送 → 重启 Web → healthz）。**服务器恢复后说一声「继续」即可一次性完成剩余上线步骤**，无需重做诊断与改动。
- 全程**未启动任何全量扫描**，生产库 `scan_jobs` / `bg_task_log` 未被写入。

---

## 六、使用说明

1. **网页**：「全市场扫描」页选择任一扫描任务 → 结果表上方即出现「📊 各大指数研判」（8 只宽基完整研判）与「🏭 行业板块研判」（关注板块 + 可展开强相关个股）；下方个股大表只显示个股。
2. **Excel**：点「📥 下载 Excel 报告」→「💾 保存」，得到 3 个工作表：`汇总报告` / `各大指数` / `行业板块`，与 18:00 cron 生成的日报同格式。
3. **日报**：`czsc-mi scan --watchlist --report`（cron 管线）生成的 `每日股票分析报告_YYYYMMDD.xlsx` 从本版本起也会带「各大指数」。
4. 板块关注范围 / 强相关个股数 / 相关窗口仍在「系统状态 → 板块关注配置」调整，保存热生效、支持一键还原默认值；关闭板块开关后网页与 Excel 的板块区块自动隐藏。
5. 结论口径不变：吸筹是**观察区间，非买点**；大盘跌破年线时「强吸筹」降级属护栏生效。

# czsc_mi 设计文档（DESIGN_DOCUMENT）

> 目标与原则、注意实现保留在 CLAUDE.md（唯一执行规范）；本文件记录落地后的工程上下文，供后续 agent 快速理解。


## 0. 维护约定（强制 · 2026-11-28 立）

> **铁规：任何 czsc_mi 相关改动，必须同步更新本设计文档，未更新则不算完成。**

- **适用范围**：czsc_mi 全部相关产物——Python/Streamlit 源码、`rust/` 全栈 Rust 重构、CLI、定时任务、飞书通知、部署/服务器/网络配置、故障诊断与评估，以及所有 W 编号交付文档。
- **执行顺序**：① 改代码/配置 → ② 在本文件登记（功能 / 根因 / 口径 / 验证 / 产物索引）→ ③ 提交推送。三步缺一不可。
- **产物登记**：新增 `/workspace` 产物时，必须在本文件第十三～十八章对应分类登记「编号 + 标题 + 产物路径 + 核心结论 + 章节结构」；W 编号连续递增，不跳号、不漏登。
- **文档归档铁规（2026-12-01 立）**：本会话及后续所有 czsc_mi 的**实现文档与设计文档**（`DESIGN_DOCUMENT.md`、`RUST_REFACTOR.md`、`README.md`、`AGENTS.md` 及全部 W 编号交付文档等所有 md）**必须全部同步到 `docs/` 目录**——产物除写 `/workspace` 外，必须在 `docs/` 留一份逐字节一致的副本，随 main 提交推送，不得遗漏。仓库根 `DESIGN_DOCUMENT.md` 为唯一主源，每次更新后必须同步其 `docs/` 副本，禁止两份分叉。违反本条视为未完成。
- **规格基线**：以 `W204_原版本完整规格基线_全量迁移对照.md` 为验收基准；Rust 全量迁移未逐项对齐前，不得宣称「完成」。
- **权威分工**：本文件是唯一工程上下文权威源；`CLAUDE.md` 管执行规范，本文件管落地事实与产物全量索引。
- **GitHub Actions 止血（2026-11-28）**：存储用量告警 0.45/0.5GB 后，`.github/workflows/ci.yml` 已加 `paths-ignore`（`.md`/`DESIGN_DOCUMENT.md`/`docs/**`/`*.xlsx`/`*.json`/`scripts/**`/`.github/**` 不触发 pytest 矩阵）；**任何 push main 的 commit message 必须带 `[skip ci]`**，避免 3 版本 pytest 矩阵消耗 Actions 存储。rust_main 分支不受 CI 监听，正常推送即可。
- **指数/板块数据源分工铁律（2026-12-02 立，用户明令"记住"）**：
  1. **指数代码与板块代码不通用**——同花顺 `881xxx` 与通达信 `881xxx` 是两套独立编码，数字相同但板块含义不同（W260 实证：`sh881109` 在通达信=种业、同花顺=化学制品）。**禁止跨体系按数字直取或套用板块名**。
  2. **板块/指数的信息（清单、名称、成分股、代码映射）优先走网络 injoyai/tdx（W263 用户明令"网上能取就不用 tdx_local"）**：injoyai/tdx（Go）内置 HTTP 服务经通达信服务器协议直取——`/tdx/zs`（604 条板块名↔880代码，含 Ref=T码）、`/tdx/hy`（5671 只行业归属）、`/block/data/index?file=block_gn.dat`（269 概念板块+成分+回填指数代码）、`/spblock`（36 大型指数成分）。实测 3 台主机交叉一致。**`tdx_local` 降级为兜底/历史对照，不再是必需依赖**（通达信本地文件：`list_blk_files`/`parse_blk_file`/`_board_name_of`/`tdxhy.cfg`/`block_*.dat`；原版 `mystery/adapters/tdx_local.py`）。
  3. **板块/指数的行情（K线、报价、分钟）统一走 `tdx_api`**（O3 tdx-api 容器 `:8080`：`/api/index`、`/api/index/all`，仅用于取行情，code 须为通达信口径且明确来源标记；injoyai/tdx 的 `/index/*`、`/kline/*` 可作同源备份，价格单位同为元×1000）。
  4. 两者职责不得混用：禁止用行情接口取板块清单/成分，禁止用本地文件取行情后冒充同花顺 881xxx；落库必须带来源标记，防静默串味。
  5. **补充实证（W263）**：`GetTdxZs` 全量 604 条 `88xxxx` 只有 880 系列、**无 881109/881102**；880710=种业(13成分)。再次坐实第 1 条——881109 跨体系含义不同，板块身份按通达信原生 880/名称为准，不按数字套用。


## 1. 概述

以 **czsc**（缠中说禅技术分析工具 v1.0.1，Rust/PyO3）为缠论识别内核，迁入
**misteryanalyze / stock_analyzer 1.22.30** 的 Mystery 规则（三振共振、主升浪、
平台、VAP-ATR、形态）、数据中枢、板块指数、扫描与日报/Web 的新产品。

- 包名：`mystery`；命令入口：`czsc-mi`；Python 3.12（venv：/home/ai/ai_runner/venv）
- 工作区：/home/ai/ai_runner/stock/czsc_mi（唯一可写仓，远端 zengjuly/czsc_mi，SSH 443）
- 只读参考：`/home/ai/ai_runner/stock/czsc`（czsc 源码）、`/home/ai/ai_runner/stock/stock_analyzer`（搬迁源）
- 生产库（只读复用）：`MYSTERY_DB_PATH=/home/ai/ai_runner/stock/data/db/mystery_cache.db`

## 2. 架构（硬约束）

```
apps (CLI/Web)
    → services.analyze / scan / sync     （唯一计算入口 analyze_one_stock → AnalysisResult）
        → core                            （纯函数 + dataclass，零 IO，禁止 import czsc）
        → adapters                        （唯一外部依赖：czsc / 扶摇 / tdx / sqlite）
```

- `mystery/core/**` 禁止 `import czsc`、禁止读网络、禁止读 DB（测试断言过）。
- 只有 `mystery/adapters/czsc_adapter.py` 可以 `import czsc`。
- 跨层只传 `mystery.core.models` 的 dataclass；禁止传递 CZSC/BI/ZS/RawBar 到 core/web。
- 一轮分析锁定一种复权 `adjust="qfq"`，写入 `BarSeries.adjust` 与 `source`。
- 板块强度只用 `sector_kline` 真实指数，禁止成分股抽样。
- Token 只走环境变量/配置注入（不入库）。

## 3. 数据模型（core/models.py）

`Bar`(dt/open/high/low/close/volume/amount/turnover/pct_chg) ·
`BarSeries`(symbol/freq/adjust/bars/source) · `ChanBi` · `ChanZs` ·
`ChanStructure`(freq/n_fx/bis/zss/last_bi_dir/last_bi_confirmed/in_zs/engine/engine_ver) ·
`MarketContext` · `MysteryBreakdown`(signal/resonance/main_wave/platform/vap_atr/patterns/checklist8) ·
`AnalysisResult`(symbol/name/trade_date/price/score/advice/true_resonance/mystery/chan/sector/financial/rule_ver/czsc_ver)

- `to_dict()` 保证 JSON 可序列化（datetime→iso，NaN→None）。
- `rule_ver` 固定 `"mystery-1.22.30-compat"`。

## 4. 数据流（services/analyze.py）

```
analyze_one_stock(symbol):
  daily  = market.fetch_bars(symbol, "1d")      # DB未过期→ths→tdx_local
  weekly = market.fetch_bars(symbol, "1w")      # 日K重采样（W-FRI, keep_latest）
  monthly= market.fetch_bars(symbol, "1M")      # 日K重采样（ME, min 10根）
  ctx    = build_market_context()               # 上证指数 + 主行业分 + 财务
  chan   = {}                                   # MYSTERY_CHAN_ENABLED=1 时（默认开，仅结构展示）
  bd     = run_rules(daily_df, weekly, monthly, ctx, chan)   # 指标加工→规则
  score, advice, true_res = scorer.combine(bd, chan)         # 默认 Mystery 原公式；混合分需另开 MYSTERY_CHAN_SCORE=1
```

- 指标加工：`core/indicators.enrich_indicators`（复刻 main.py `_calculate_all_indicators`
  全链：均线/排列/MACD/RSI/量比/换手率/量价/OBV）。
- 评分 = 共振评分×0.6 + 主升浪信号40×0.4（`comprehensive_signal_analysis`），
  与旧仓 1.22.30 完全一致。

## 5. 数据源与新鲜度（adapters/market.py）

优先级：**本地库(SQLite) 未过期 → ths_official → tdx_api → tdx_local**（W2-A 接入 tdx-api 容器）。
> 板块/指数**信息层**（清单/成分/行业归属/代码映射）W263 起优先走 injoyai/tdx 网络服务（见第 0 章数据源分工铁律第 2 条），tdx_local 仅兜底；此优先级 pertains 个股/行情 K 线，不含板块信息层。

- 新鲜度参照：在线交易日历（akshare，TTL 600s，盘中 15:30 前回退昨日）
  → 本地 MarketDB 最新日 → .day 文件最新日。
- DB 过期 → ths_official：本地 MarketDB(DuckDB) 秒读 → 若 MarketDB 也滞后
  （新鲜度检查）→ fuyao.py 子进程在线拉最新（HITHINK key 走环境变量）。
- 指数：DB 优先（允许 3 天滞后，通达信未同步属正常）→ ths → tdx_local。
- **板块/指数信息 vs 行情分离（2026-12-02 用户明令，见第 0 章铁律 / W260）**：信息层（板块清单/名称/成分股/代码映射）走 `tdx_local` 本地文件（原版 `tdx_local.py` 的 `list_blk_files`/`parse_blk_file`/`_board_name_of`/`tdxhy.cfg`/`block_*.dat`）；行情层（K线/报价/分钟）走 `tdx_api` 容器 `/api/index`。**指数代码与板块代码不通用**（同花顺 881109=化学制品 ≠ 通达信 881109=种业），严禁用 tdx_api 的 `sh881xxx` 行情直接补同花顺 881xxx 板块 K 线——会串味污染 `sector_kline`。
- 周/月：统一日K重采样（`resample_engine: mystery`），口径与旧仓 kline_resampler
  一致（W-FRI/ME、agg first/max/min/last/sum/sum/sum、min_bars 周3月10、最新周期豁免）。
- 换手率：ths 数据无换手率列（None，与旧仓一致）；tdx .day 无 → 从 SQLite 按日期补齐+ffill。

### 5.1 关键坑（2026-08-27 实测）

- **MarketDB（/home/ai/ai_runner/stock/Financial-API/data/market.duckdb）滞后于在线**
  （本地 08-21 vs fuyao 在线 08-26/27）：必须做新鲜度检查，否则用旧行情冒充当日。
- **fuyao 子进程有限流**：连续调用会空返回；ths 空 → tdx_local 兜底（.day 原始价，
  与 qfq 有细微差异，金标价格断言可能瞬时失败，重跑即可）。
- **DB 代码格式 `sh.600519`** vs 内部 `600519.SH`：统一走 `adapters/codes.db_code_of()`。
- **upsert_kline 用 COALESCE 保护 turn**：ths 数据 turn=None，直接覆盖会清掉
  baostock 同步的历史换手率（INSERT OR REPLACE 教训）。
- **旧系统实际"同花顺优先"**：fetch_daily 主源链 ths_official 第一，增量合并最后兜底；
  金标三只票全部来自 fuyao（DB 过期时）。

## 6. 缠论适配（adapters/czsc_adapter.py，P2）

- czsc 1.0.1（PyPI，作者 zengbin93；本地 czsc/ 为同源 Rust 版，无 wheel 需编译，
  直接用 PyPI 轮子）。API：`format_standard_kline(df, freq)`（列 symbol/dt/open/high/
  low/close/**vol**/amount）→ `CZSC(bars, min_bi_len)` → `bi_list/zs_list/fx_list`。
- BI：`direction`（中文"向上/向下"）、sdt/edt（datetime）、high/low；
  ZS：zg/zd/gg/dd/sdt/edt/is_valid/bis；`c.finished_bis` 判最后一笔是否确认。
- 只进 `AnalysisResult.chan`（freq→ChanStructure）。**混合分 S_chan 已于 0.10.0（6C）
  替换为标定规则表（docs/010.md §9）**：无日线结构 50；末笔确认 up/down ±12；
  收盘价 vs 末中枢 above+8/in+2/below−8（老缓存回退 `in_zs`+5）；日周同向 ±8；
  czsc 买卖点标签 一/二/三买 +10、一/二/三卖 −10（「其他」/无标签 0，不猜）；
  底背驰 +10 / 顶背驰 −10；夹紧 [0,100]。权重 `0.55/0.25/0.20` 不变。
  **年线滤网未通过 → 混合分强制 0**（一票否决语义）。**生产默认 `chan.score: false`
  （MYSTERY_CHAN_SCORE 缺省 0），综合分 = Mystery 1.22.30 原公式**；混合分仅结构开+
  分开关同时为 1 才生效，该路径 `rule_ver=mystery-0.10.0-chan`（勿与 1.22.30 金标比
  绝对值）。买卖点/背驰标签仅由 `CzscAdapter.signal_flags` 在混合分路径生成，分关零开销。
- chan_cache：`store.chan_cache` 表（symbol/freq/trade_date/czsc_ver PK），
  行情日或 czsc 版本变化才失效。
- **缠论图 W4 起 plotly 自绘**：`CzscAdapter.plot_figure(series)` → plotly Figure
  （K线 + MA 5/10/20/55/233/610 + 分型虚线/笔实线 + 中枢矩形 ZG-ZD/GG-DD +
  成交量 + MACD(12,26,9,×2，czsc 首值种子 EMA 口径)）。弃用
  `czsc.utils.plotting.lightweight.plot_czsc`（其 MainPane 只画 SMA5/20 且不画
  中枢区间，无法满足展示需求）。MA/MACD 在全集 K 线上计算再截尾窗（长周期
  均线有暖机值）；涨红跌绿，配色沿用 czsc 历史主题。`plot_html` 保留为
  `plot_figure(...).to_html(include_plotlyjs="cdn")` 的兼容壳。

## 7. 入口（P3 + 002.md W1-W2）

- CLI：`czsc-mi analyze --stock sh600519 [--quick]`（输出 JSON）/
  `daily --watchlist [--symbols ...] [--limit] [--min-score]`（写
  `{OUTPUT_DIR}/每日股票分析报告_{YYYYMMDD}.xlsx/.html`，Excel 评分=analyze score）/
  `scan --limit 100 [--min-score] [--signal vap_atr|chip_low|true_resonance] [--no-persist]`
  （逐票 `analyze_one_stock(include_detail=True)` + `core.scan_signals.classify` 三类信号，
  写 `scan_jobs`/`scan_results`，同日重复扫描默认新 job；**W69 起**落库前把
  三浪主升结论合并进每条结果，随 `payload_json` 落库，逐票打印 `三浪=`，
  末尾输出组合总风险摘要，日报 Excel/HTML 与 Web 扫描表直接展示，见 §12.10）/
  `sync --period daily [--period weekly] --days 365 [--symbols ...] [--limit] [--force]`
  （断点 `data/sync_checkpoint.json`，参数变化丢弃旧断点，中断再跑跳过已完成；
  周/月由日K重采样写入；证券列表为空报错退出）
- 审计：`czsc-mi audit --period daily [--json] [--verbose]`（W58 新增，纯只读
  巡检 `stock_kline_data`：重复主键/空非正收盘价/OHLC 逻辑错误/量>0 额缺失/
  交易日跳空>7天；不执行任何写操作，适合定期/CI 巡检）。
- 策略扫描：`czsc-mi wave3 [--watchlist|--symbols ...|--market] [--limit N]`
  `[--equity 资金] [--risk-pct 比例] [--strict] [--json] [--verbose]`
  （W68 新增，**只读**：逐票评估日/周/月位置 → 三浪结构 → 九条铁律 →
  十步流程 → 仓位，再按相关系数合成组合总风险并等比缩放仓位。
  默认纯本地日 K、周/月由本轮同一份日 K 重采样派生；不写
  `scan_jobs`/`scan_results`、不改 `AnalysisResult`、不产出综合评分。
  `--online` 才走统一多源出口。独立 CLI 保持纯只读；**W69 起**同一套规则已
  合并进 `czsc-mi scan` 的扫描结果（见 §12.10）。详见 §12 与
  `docs/W68_三浪主升策略扫描.md`）。
- Web：`streamlit run mystery/apps/web/app.py`（七视图：个股/自选/扫描/板块钻取/
  真三振池/系统状态/板块强度表，只调 Service；session 只存结果 dict；
  渲染与计算分离，不用 st.stop()；个股页 chan 开启时 plotly 自绘缠论图，
  支持 日线/周线/月线 切换，`st.plotly_chart` 原生渲染；W5 起「分析明细」
  展示 均线排列/破五反五/量价/筹码/换手率/多周期，财务补 EPS/股息/利润率；
  W6 起个股/自选输入改名称搜索 selectbox（`_stock_pick_options` 缓存全市场），
  全市场扫描与板块钻取支持后台扫描（线程任务 `_bg_launch`，进度自动刷新，
  结果落 `scan_jobs`/`scan_results`），系统状态与扫描页可查最近任务结果；
  W7 起扫描结果表/真三振池下方可「下载 Excel 报告」（同 daily 格式；web
  扫描落库缺明细，下载时按需补详情 `_enrich_scan_rows`，`excel_bytes`
  生成 bytes 经 `st.download_button` 下载）；W14 起 Excel 为单「汇总报告」
  页：取消个股详情 sheet，全部个股详情并入汇总列，并新增年线过滤系统
  各条件达成情况列（来自 `mystery.signal['年线条件']`，analyze 阶段逐项判定）。
  W10 起扫描结果表「详情」列超链接带 `nav_key/nav_idx`，点击直达个股页并
  恢复「上一只/下一只/返回列表」导航；W10-fix4 起导航列表存进程级缓存
  `mystery/apps/web/nav_cache.py`（LinkColumn 新标签页 = 全新 session，
  session_state 不共享，必须进程级共享；TTL 30 分钟，nav_key 过期/未知时
  退化为独立查看不报错）；无 `nav_key` 的直达链接（收藏/外部）不显示导航。
  W10-fix 起扫描结果表增加判定列：年线滤网/周线锚定/破五反五/主升浪8项
  （年线滤网等来自 `mystery.signal`；主升浪8项来自 `checklist8.满足数量`，显示
  纯数值 int 便于表格过滤/排序；只展示不改判；表格数据构建抽为纯函数
  `_scan_table_data`，渲染与计算分离）。
- verify：`python scripts/verify_unified_analysis.py` —— 个股/扫描/CLI 三路径
  score 差 ≤ 1 + 金标对比。

## 8. 测试与验收

- `pytest -q -m "not integration"`：501 passed, 15 deselected（models/core 合成 OHLC/czsc adapter
  mock K 线/金标 ≤ 1/scan_signals 三类信号/缠论图 plot_figure/technical 快照/
  Excel 单汇总页回归 + CLI 默认 THS 环境注入回归 + 换手覆盖率 QA + 除权事件股本重拉；
  W68 新增 `tests/test_wave3.py` 39 项（三浪结构/九铁律/十步流程/仓位/组合风险/只读守卫）；
  W69 新增 `tests/test_w69_scan_wave3.py` 18 项（附加字段/落库 payload_json/组合摘要/
  开关与降级/日报列/内存 SQLite 端到端）；
  W71 新增 `tests/test_w71_resonance.py` 27 项（三振正例/85 边界/高位否决/缺数据降级/
  三级共振严格腿与动态归因/行业腿对齐/signal↔resonance 同源/重复计算消除/
  综合评分不变/集成链路真触发）；
  W72 新增 `tests/test_w72_resonance_options.py` 26 项（默认零变化/选项非法回退/
  85 阈值与资金门槛参数化/严格年线大盘腿/指数滞后诊断与降级/env→core 注入链路/
  缓存键隔离/三级共振可过滤/classify 契约不变/W71 门闩回归）；
  web 页面冒烟自 v0.10.14 起归入 integration 池：`pytest -m integration` 本机跑）。
- 金标 fixtures：`tests/fixtures/gold_{sh600519,sz000001,sh600150}.json`
  （由旧系统 `unified_stock_analysis` 生成，2026-08-27）。
- 三只票 score：0.0 / 49.0 / 0.0，与旧系统 0 分差（价格/日期/行业分全一致）。
- 数据源不可用时金标测试自动 skip（不阻塞离线 CI）。

## 9. 阶段状态

| 阶段 | 内容 | 状态 |
|------|------|------|
| P0 | 骨架/models/空Adapter | ✅ 0.1.0 |
| P1 | 规则迁入+金标（chan 关，分差≤1） | ✅ 0.2.0 |
| P2 | CzscAdapter 只展示（不进评分） | ✅ 0.2.0 |
| P3 | CLI/scan/sync/verify/Web 收口 | ✅ 0.3.0 |
| P4 | 小权重缠论分公式（0.55/0.25/0.20，年线滤网否决保护；生产默认关 `score: false`） | ✅ 0.4.0 |
| W1 | 报表（Excel/HTML，daily 落盘）+ 扫描三类信号写库 | ✅ 0.5.0 |
| W2 | sync 断点/多周期 + tdx_api 接入 + Web 真三振池/系统状态/板块强度表 | ✅ 0.5.0 |
| W3 | plot_czsc 嵌入个股页 + Excel 缠论列 + daily_pipeline.sh + 去绝对路径 | ✅ 0.5.0 |
| W3-perf | indicators 逐行索引→numpy 向量化（712x，新旧 57 列逐元素一致）；web 名称搜索/侧栏列表加缓存；个股分析 66s→5s | ✅ 0.5.0 |
| W4 | 个股页缠论图增强：plotly 自绘（K线+MA 5/10/20/55/233/610+分型/笔+中枢矩形+量+MACD）；日/周/月切换；chan 摘要补月线 | ✅ 0.6.0 |
| W5 | 个股页补齐技术面明细：均线排列/破五反五/量价/筹码/换手率/多周期（technical 快照，仅展示）；财务补 EPS/股息/利润率；换手率缺失不伪造 | ✅ 0.7.0 |
| W6 | Web 交互升级：个股/自选输入改名称搜索 selectbox（缓存全市场）；全市场扫描/板块钻取支持后台扫描（线程任务+进度自动刷新+结果落库）；系统状态与扫描页新增「最近扫描任务与结果」查询入口 | ✅ 0.8.0 |
| W7 | 扫描报告下载：扫描结果/真三振池下方「下载 Excel 报告」按钮（汇总 sheet + 每只个股详情 sheet，与 daily 的 `write_excel` 同格式）；web 扫描落库缺 VAP/平台明细，下载时按需 `include_detail=True` 补详情再生成 | ✅ 0.9.0 |
| W7-fix | 后台扫描任务仓库从模块级 dict 改为 `st.cache_resource` 进程级 store（Streamlit 每次 rerun 重跑脚本顶层，模块级 dict 被重置 → 后台任务全丢"暂无后台任务"；改为跨 rerun/session 共享同一对象后任务/进度/结果保留），新增跨 rerun 持久回归测试 | ✅ 0.9.1 |
| W8 | Excel 报告导航对齐 misteryanalyze fa1444ff：汇总报告「代码」列超链接 → 对应个股 sheet A1（`Hyperlink.location` 内部引用，避免外部 target 补全文件路径）；个股 sheet 第 1 行导航 首页(→汇总报告)/前一页/后一页（跟随 results 顺序，首尾无对应链接）；daily 落盘与 web 下载共用 `_build_buffer` 同时生效；新增 `test_excel_hyperlinks.py` 回归（无死链校验） | ✅ 0.9.2 |
| W8-fix | tdx_api 交易所判定 bug：内部格式 `600000.SH` 因 `startswith('sh')` 恒 False 被误判为 BJ → 请求 BJ600000 永远返回空 → 降级链 ths→tdx_api→tdx_local 全空、sync 卡死。改用 `codes.to_tdx_api()` 统一归一（兼容 600000.SH/sh600000/SH600000），指数 `/api/index` 判定同步修正 | ✅ 0.9.2 |
| W8-env | czsc-mi CLI 入口自动补 THS 默认路径：未设 `THS_FUYAO_SCRIPT`/`THS_MARKETDB_DIR` 时从仓库 sibling（`../Financial-API`）推导注入（路径存在才设，不写死单机绝对路径；须在 `load_config()` 展开 `${THS_...}` 前调用）；新增 `test_cli_default_ths_env.py` 回归 | ✅ 0.9.3 |
| W8-fix2 | sync 写库 key 不一致导致数据永远"过期"：sync.py 用 `code if '.' in code` 原样保留内部格式 `600010.SH` 写库，而读取走 `db_code_of()=sh.600010` → 每次写入新行、读取看到旧行，新鲜度检查永远失败。改用 `db_code_of()` 统一；market.py 降级链加新鲜度择优（ths 落后参照日不再短路，继续尝试 tdx_api/tdx_local，fuyao 晚发布一天时自动取更新源）；清理历史脏格式行 | ✅ 0.9.4 |
| W9 | 主升浪满足数量修正：checklist 统计含 `平台范围`(dict, truthy) 被误计 → 满足数量+1，改只统计 8 项布尔指标。财务数据链路：analyze 本地库缺 ROE 时走 fuyao 在线补齐（`valuations-snapshot` PE/PB + `financials-indicators` 扣非加权ROE/毛利率/净利率，最近已披露季度优先）并回填 `set_financial`，下次命中缓存；db.py 增 `set_financial` upsert | ✅ 0.9.5 |
| W9-fix | 板块成分同步能力补齐（修复「板块钻取：创新药 ths_886015 暂无成分股」）：czsc_mi 缺写 `stock_sector_rel` 的入口（存量 9000+ 行系旧仓迁来，只覆盖 881/884 行业板块；388 个 ths_ 概念板块无成分）。新增 `ThsClient.fetch_constituents`（index-constituents，入参 ths_886015/886015/886015.TI 归一 → 886015.TI，fuyao 只认 .TI，重试 3 次 timeout=120）+ `MysteryDB.upsert_stock_sector_rel/upsert_sector_meta/ensure_sector_meta`（stock 归一 sh.600519、sector 归一 .TI；概念成分 is_primary=0 不覆盖主行业；ensure 不覆盖已有板块名）+ `sync_sector_constituents` 服务 + CLI `czsc-mi sector-sync --sector <code>`；web 钻取空成分提示给出确切同步命令。北交所 920xxx.BJ 被内部代码归一拒绝（仅 SH/SZ），跳过不中断。实测 886015 创新药 277 成分 → 268 落库，get_sector_stocks 可查；新增 5 个离线单测 | ✅ 0.9.6 |
| W10 | 扫描结果「详情」超链接导航：链接带 `nav_key/nav_idx`，进入个股页恢复「上一只/下一只/返回列表」；列表存 session `<key>_nav_rows`，无 nav_key 的直达链接保持独立查看；新增 2 个 AppTest 回归（恢复导航/无导航） | ✅ 0.9.7 |
| W10-fix | 扫描结果表增加判定列：年线滤网/周线锚定/破五反五/主升浪8项（年线滤网等来自 `mystery.signal`，主升浪8项来自 `checklist8.满足数量` 显示 N/8；只展示不改判；表格数据构建抽纯函数 `_scan_table_data`，渲染与计算分离） | ✅ 0.9.8 |
| W10-fix2 | 扫描结果表「主升浪」列改为「主升浪8项」显示满足数量（来自 `checklist8.满足数量`，与 Excel/HTML/个股页口径一致） | ✅ 0.9.9 |
| W10-fix3 | 扫描结果表「主升浪8项」改为纯数值 int（去掉 N/8 文本），便于表格过滤/排序；缺失显示空 | ✅ 0.9.10 |
| W10-fix4 | 扫描结果「详情」导航列表从 session_state 改存进程级缓存 `mystery/apps/web/nav_cache.py`（LinkColumn 新标签页 = 全新 session 不共享 state；TTL 30 分钟，过期/未知 nav_key 退化为独立查看不报错） | ✅ 0.9.11 |
| W11 | 定时管线去重与提速：①下线重复 crontab `daily_stock_report.sh`（与新 daily_feishu.sh 双管线 18:00 并发跑同一 SQLite，互相锁竞争致 86 只耗 100 分钟；xlsx 链接+git push 职责并入新管线）②`czsc-mi daily` 逐股串行改 `--workers`（默认 4）ThreadPoolExecutor 并发，DB 层已有 `_lock` 线程安全，实测稳态 21min→5min ③feishu_notify 补 xlsx GitHub raw 下载链接（quote 编码）④daily_pipeline 末尾 git push 报告 | ✅ 0.9.12 |
| W12 | 18:00 管线提速（62min→约13min，冷场景实测）：①`_batch_presync_from_duckdb` 增量化——旧实现 5222 只逐股全历史拉取+全行 upsert 写 4.2GB SQLite（约50分钟黑盒，日志不可见），改为「DuckDB 一次 GROUP BY 全市场 MAX(date) 预筛 → 只对非最新票查增量行 `date > cache_last` → 只 upsert 增量行」，冷场景实测 10.6min，并加 INFO 耗时日志（写入只数/检查数/耗时）②修 `MysteryDB.get_financial` 永远返回空的 bug——`report_date`（'2026-2' 字符串）被塞进 `float()` 抛 ValueError 被 except 吞掉，86 只自选每天逐股 2 次在线补财务；修复后本地 ROE 直接命中（600938 roe=10.2 验证）③`fetch_index` 会话级缓存（`_index_cache`+锁，仅无 start/end 切片时）——daily 86 只逐股 build_market_context 共享一次指数获取；④`fetch_index` ths 分支改调新增 `ThsClient.get_index_daily`（fuyao `index-historical` 专用接口）——旧调 `get_daily`（prices-historical）对指数代码返回空，每天逐票白等 0.8s 后降级 tdx_local（指数停在 09-04 旧数据）；修复后 source=ths_official 且指数数据更新到最新交易日 | ✅ 0.9.13 |
| W12b | 18:00 管线 sync 再提速（2026-09-11 生产实测 62min→7.3min）：`_batch_presync_from_duckdb` 从「逐股查 DuckDB 增量（~0.14s×5222≈12min 冷场景）→ 逐股 upsert_kline」改为「一次全市场增量查询（`WHERE date > 全局基准 min_last`，DuckDB 内聚合秒级）+ pandas groupby 按各票 cache_last 过滤增量 + `upsert_kline_many` 单大事务 executemany（5200 事务 7.9s→0.05s）」；db.py 新增 `upsert_kline_many`。生产实测 sync 32s + daily 86 只 6.5min（ThreadPool 4，CPU 175% 受 GIL 限制，为当前唯一瓶颈）+ git/飞书 11s；降级失败股（次新无数据）由行情链负缓存秒级返回 | ✅ 0.9.14 |
| W13 | daily 提速（86 只 6.5min→68.7s，2026-09-11 实测）：①`czsc_adapter._to_df` dt 批量一次 `pd.to_datetime`——旧逐根调用 `pd.to_datetime(b.dt)` 约 2945 次/票、占单票分析 40%+ 耗时；列表一次性转换走 C 向量化，单只 sh600519 5.96s→0.76s（cProfile）②`czsc-mi daily` 共享 `AnalysisService` 实例——旧模块级 `analyze_one_stock` 每只 new service（重复初始化 SQLite 连接/指数/日历缓存），4 线程并发实测独立 svc 慢 3 倍+（10 只 27s→8.8s，86 只 390s→68.7s）。金标三只改前后分数/建议/价格逐字段一致；`_to_df` 字符串与 datetime 输入输出一致性单测通过 | ✅ 0.9.15 |
| W14 | Excel 单汇总页：取消个股详情 sheet（原 `_detail_rows`/导航/代码列超链接删除），个股详情全部以列并入「汇总报告」（section 前缀防跨段同名冲突，与核心列同义项不重复，冻结首行+表头加粗）；新增年线过滤系统各条件达成情况列（收盘价>MA250 / 收盘价>MA60 / 均线多头排列 / MA5·10·20·60>MA250，来自 `signal['年线条件']`——`mystery_rules._basic_filter_checks` 逐项判定写入，`basic_filter` 旧签名与判定语义不变，报表只读不改判）；web 下载与 daily 落盘共用 `_build_buffer` 同时生效；`tests/test_excel_hyperlinks.py` → `test_excel_summary.py`（单 sheet/年线列/详情列/无超链接回归）；pytest.ini testpaths 修 JSON 列表写法（`["tests"]` → `tests`，消除 warning） | ✅ 0.9.16 |
| W15 | 全市场扫描提速（实测单只 ~0.9s、5222 只串行 ~80min）：①`MarketDataClient.resample_bars`——周/月由已取日 K 直接重采样派生，`analyze_one_stock` 不再重复读库（旧 `fetch_bars('1w'/'1M')` 内部再读一遍完整日 K 5038 根+重采样，每只 ~0.3s 白花；新旧路径周/月数据与评分逐字段一致）②`scan_market` 并行：ThreadPool 实测 GIL 完全串行无收益（32 只 29.7s vs 串行 29.3s）→ 改进程池（fork，默认 4 进程，batch=16 切成 300+ 任务均衡分发；冷缓存场景实测 2x，首次全市场预计 ~50min）；Pool 创建/运行异常自动回退线程池；`MYSTERY_SCAN_WORKERS` env 可调；拆分 `_scan_worker`/`_scan_thread_worker`/`_persist_or_return`，min_score 过滤在 worker 内（进度按批精确回报），进程/线程结果一致性验证通过 | ✅ 0.9.17 |
| W16 | 扫描结果表增加年线系统与主升浪具体指标列：年线 7 项条件（价>MA250 / 价>MA60 / 均线多头 / MA5·10·20·60>250，来自 `signal['年线条件']`）+ 主升浪 8 项指标（长期横盘 / MA60向上 / 突破平台 / 放量2倍 / 回踩+金叉 / RSI>50 / 资金流入 / 板块走强，来自 `checklist8`），✅/❌ 展示、缺失为空，只读不改判；新增 `_yl_flag`/`_mainwave_flag` + `_YEARLINE_DISP`/`_MAINWAVE_DISP`；test_scan_table_shows_signal_flags 扩展新列与值映射断言 | ✅ 0.9.18 |
| W17 | 每日任务改「定时触发后台扫描自选股 + 生成 Excel 报告」：`czsc-mi scan` 新增 `--report`（扫描落库后生成 Excel/HTML 日报，文件名与 daily 一致 `每日股票分析报告_YYYYMMDD.xlsx/.html`，飞书 xlsx 链接与 git push 段零改动）；`--limit` 默认逻辑改为 `--watchlist` 时全自选（原默认 100 会截断自选）、全市场仍防呆 100；`daily_pipeline.sh` 的 2/2 由 `daily --watchlist`（只出报告不落库）改为 `scan --watchlist --report`——自选股走 scan_market 落 `scan_jobs/scan_results`（Web 真三振池/扫描页可查，feishu_notify 本就读 scan_jobs + 最新 xlsx）。真实验证：86 只自选落库 job#27、Excel 单汇总页 65 列/87 行 | ✅ 0.9.19 |
| W18 | 扫描历史同类型只保留最新一份：`scan_jobs` 加 `scan_type` 列（schema.sql + `_init_db` 旧库自动 ALTER 补列，幂等）；`_write_scan_batch` 先删同类型旧 job 及其 results 再插新；`scan_market` 加 `scan_type` 参数（None 自动推断：watchlist→'watchlist'、universe→'sector'、否则 'market'）；Web 板块钻取传 `sector:{板块名}`（不同板块各一份）；「最近扫描任务」显示 `[类型]` 标签。存量历史 28 条 market（迁移默认值）在下次全市场扫描时自动收敛为 1 条；新增 3 个离线测试（同类型覆盖/类型隔离/旧库迁移） | ✅ 0.9.20 |
| W19 | Web 稳定性：①`start_web.sh` stop 加固——TERM → 等 `STOP_TIMEOUT`（默认 8s）→ 仍存活 KILL -9 → 最终确认失败报错并保留 PIDFILE 不假成功；按命令行 pgrep 兜底收集进程（PIDFILE 失效/多实例残留也能杀干净）；status 遇 PIDFILE 失效自动修复。②systemd 用户服务 `czsc-mi-web.service`（崩溃自动拉起 Restart=always + 开机自启 enable+linger；环境变量对齐 start_web.sh+.stockrc；模板同步 scripts/）——事故复盘：2026-09-13 Web 被 SIGKILL（约 6h 运行后）导致无法访问，旧进程 D 状态占端口致 restart 假成功。③`start_web.sh` 检测 systemd 已启用时提示改用 `systemctl --user`（`SYSTEMD_FORCE_LEGACY=1` 可强制旧逻辑）。实测：kill 主进程后 NRestarts=1 自动拉起、HTTP 200 | ✅ 0.9.21 |
| W20 | 文档与开关对齐（006.md 阶段 0）：明确两个独立开关——结构展示 `MYSTERY_CHAN_ENABLED` 默认开、混合分 `MYSTERY_CHAN_SCORE` 默认关（综合分 = Mystery 1.22.30）。README 环境变量拆两个、删「CHAN_ENABLED=0 即关分」；DESIGN §4/§6/§9/§10、AGENTS §2.5、scorer.py docstring 统一为「P4 公式已落地、生产默认 score:false」；`daily_pipeline.sh`/`daily_feishu.sh`/`start_web.sh`/systemd service 显式 export 两个开关。验收：未设 env 时 chan_enabled()=True、chan_score_enabled()=False（实测通过），102 离线测试全过 | ✅ 0.9.22 |
| W21 | schema migration 框架（006.md 阶段 1）：`MysteryDB._init_db` 执行 schema.sql 后按序应用 `migrations/*.sql`；记账表 `schema_migrations(id, applied_at)`，语句级执行、容忍 duplicate column（新库幂等）；零散 ALTER（W18 scan_type）收编为 001；新增 002 `analysis_cache`（symbol+trade_date+cache_key 主键，含 rule_ver/chan 开关/czsc_ver/bars_fingerprint）、003 `float_share_snapshot`+`stock_kline_data.turn_source`。测试 `test_store_migrations.py`：新库/旧库迁移保历史/重复初始化幂等 | ✅ 0.9.22 |
| W22 | 换手率治理（006.md 阶段 2）：`core/turnover.py` 纯函数（turn=volume/float_shares×100、手→股、0<turn<80 越界丢弃、股本=流通市值/last_price、>3% 跳变才覆盖、近端洞 ≤5 日 ffill）；`adapters/ths.get_auction_snapshot`（final 批 100 只，auction_turnover_pct 禁用）；`services/sync_shares.py`（低频：--force 初始化/周对账）；`services/sync_turnover.py`（每日仅派生：当日空 turn→calc_float、legacy/official 绝不覆盖、无股本保持 unknown、覆盖率 QA）；CLI `sync-shares`/`sync-turnover`；`daily_pipeline.sh` 1/3→2/3→3/3 加派生步骤；股本周对账 cron（周日 09:30 自选 86 只）。实测：86 只快照初始化成功、9-11 行 as_of(9-14)>当日不回填（守规范）、测试 9 项全过 | ✅ 0.9.22 |
| W23 | 分析结果缓存（006.md 阶段 3）：`store/cache.py`——`bars_fingerprint`（根数+末根 dt/close/volume 的 sha1）、`make_cache_key`（adjust+rule_ver+归因串 D/C/S+czsc_ver 的 sha1）、`AnalysisCache.get/put`（payload=to_dict JSON）；`analyze_one_stock(use_cache)` 头读尾写、`_result_from_payload` 还原 AnalysisResult（含 MysteryBreakdown/嵌套 dict 明细，综合分经 combine 复算一致）；sync 写 K 线（`upsert_kline`/`upsert_kline_many`）同事务 DELETE 该票 analysis_cache（点号格式归一）；scan 链 env `MYSTERY_SCAN_CACHE` 门控（默认开）。设计修正：epoch 曾入键，因 analyze 在线降级自动落库会自触发失效抖动而移除，改为写入即删。实测：现网二次调用 0 次重算（命中）、关键字段一致、125 离线测试全过（新增 11 项缓存回归） | ✅ 0.9.23 |
| W24 | 扫描提速（006.md 阶段 4，不改年线语义）：`_analyze_chan` 非日频 series 由 `fetch_bars`（重复读日 K 再 resample）改为 `resample_bars(daily)` 复用主流程已取日 K；主流程 W15 起已 resample、scan worker 复用 AnalysisService+W23 缓存、不增线程池（GIL 无收益）。实测（scripts/w24_bench.py，50 只样本）：resample 路 vs fetch 路规则分差 max=0.000（验收 ≤1）；每票非日频数据获取 0.206s→0.056s，省 ~0.15s/票 ≈ 全市场 5562 只省 ~14min；125 离线测试全过 | ✅ 0.9.24 |
| W25 | 扫描写库职责单一（006.md 阶段 5）：角色分工——① sync/每日管线写 kline/财务/板块/turn 派生+失效 analysis_cache；② sync-shares（周日 cron）仅股本快照；③ `czsc-mi scan`（**18:00 cron 为扫描写库固定写手**）写 scan_jobs/scan_results（同类型只留最新）；④ Web 默认只读 job，点「扫描」与 cron 互斥——`scan_market` 入口 flock 文件锁（`<db>.scanlock` 记录持有者 pid+时间），并发第二方**拒绝不排队**（进程退出/崩溃自动释放，无残留状态）；`--force`/`no_persist` 不加锁；Web 前台按钮捕获 RuntimeError 显示原因。实测：5 项锁语义测试全过（外部进程探测拒绝/崩溃自动释放/no_persist 与 force 旁路）、130 离线测试全过 | ✅ 0.9.25 |
| W26 | 007.md 三项：a) 规范/文档对齐代码现状（AGENTS 核对无需改、DESIGN §11 两句旧文案更新、README 补 sync-shares/sync-turnover 命令、migrations/README.txt 更新为迁移框架已落地——纯文档）；b) 换手覆盖率可观测：`turnover_coverage()` QA（近 20 交易日 turn 覆盖/股本可派生率）+ 日报 Excel 页脚行与 HTML 头部 `.qa` 行 + `sync-turnover --backfill-days`（回填仅 CLI，不进管线）+ scan 摘要日志结构化；不改 chip_low 判定与综合分；c) `sync-shares --from-adjustments [--since]`：本地 MarketDB `raw_adjustment_events` 筛送转/增发事件票（无事件零 HTTP 秒回），事件票 ≤3% 也写新 as_of 锚点（unchanged_event 计数），对账状态文件 `<db>.shares_state` 供 since 默认值，插入 daily_pipeline 2/4 步。实测：新增 11 项离线测试、141 全过、金标三只分差 0 | ✅ 0.9.26 |
| W27 | 008.md 四项（不升 rule_ver、不改 chip_low 阈值、不回填 date<as_of、不开阶段6）：a) P0 覆盖率 QA 双口径——日报 QA 行分【自选】/【全市场】两行（自选口径才是 18:00 验收指标，实测自选 86/86 有快照 46.4% vs 全市场 86/5559 44.5%）；b) P3 管线可观测——daily_pipeline 2/3 步退出码写 `<output>/pipeline_status.json`，日报页脚与飞书正文附「股本刷新/换手派生」状态行（仍不阻塞 scan）；c) P2 事件筛子探测——raw_adjustment_events 实测无回购注销/解禁/类型列，保持送转+增发口径，缺口写入 §11；d) P1 周日铺快照——`sync-shares --fresh-skip-days N`（fresh 票跳过 HTTP、事件票豁免）+ `scripts/weekly_shares.sh` 周日 10:00 cron（先自选后全市场，断点重跑安全）。实测：142 项离线全过、金标三只分差 0 | ✅ 0.9.27 |
| W28 | 009.md 四项（约束同 006–008）：a) W28a QA 第二口径——`turnover_qa_stats` 增加 fillable_rows/filled_rows/fillable_coverage/as_of_min/p50/max/skipped_before_asof/no_shares（只统计「有快照且 date≥as_of 且 volume>0」的根，只读不改写入），日报每口径附「可填覆盖率 | 快照 as_of 区间 | as_of前空turn n」明细行（实测：可填 0/2 根、as_of前 1898 根 → 46.4% 缺口全为 as_of 挡住的合法空窗，非派生失败）；b) W28b 周脚本可失败——weekly_shares.sh 自选 <只数×0.9 或全市场 <`WEEKLY_SHARES_MARKET_MIN`(默认1000) → exit 1，写 `<output>/weekly_shares_status.json`，双口径 QA 入日志，周一日报页脚 7 日内显示「上周铺盘 ✅/❌ market_with_shares=N」；c) W28c 运维——crontab 周日 10:00 已挂，自选 `--backfill-days 20` 已人工执行（当前 as_of=09-14 晚于窗口内多数 K 线，86 根计 skipped，属预期）；d) W28d 事件表列集守护测试（新列出现即红、提示扩口径，不猜列名）。实测：145 项离线全过、金标三只分差 0 | ✅ 0.9.28 |
| W29 | 观测补丁（009 后续 §3，不改判定公式）：a) `turnover_qa_stats` 增 fillable_days/shortfall_to_20，日报可填行附「可填日从 as_of 起还差 N 个交易日才满 20 根」人话，防把 46% 当故障；b) `sync-turnover` 当日 calc_float=0 且存在可填未写根 → stderr ERROR + exit 1（进 pipeline_status turnover_derive=fail；回填模式合法豁免）；c) weekly_shares.sh 铺盘达标后自动 `--backfill-days 20`（纯本地、不越 as_of）。145 全过 | ✅ 0.9.29 |
| 6A | 阶段6A 缠论摘要加深（010.md，展示层，不进 `chan_score`、不升 `RULE_VER`）：`ChanStructure` 新字段 `zs_position`（close vs zd/zg，价格口径，替代时间口径 `in_zs` 展示）、`leave_zs`（末笔方向+价出 zg/zd）、`bi_stretch`（末笔幅度/末中枢高度）、`n_zs`/`last_zs_finished`（暴露已有）；`bs_flag`/`divergence` 空占位（czsc 信号机不进分关路径）。`chan_from_dict` 缺键容忍（老缓存兼容）。展示落点：Excel/HTML/Web 三处 +「未进综合分」标注。回归 148 全过；金标脚本 sz000001 因行情漂移（年线滤网 09-14 起破）失效，基线代码同样 0 分，非 6A 回归 | ✅ 0.9.30 |
| 6B+6C | 阶段6B 标定（`scripts/calibrate_chan.py`，30 只快照：旧表 70% 挤 40-60 区分度不足，新表拉开两端 meanΔ=7.1/maxΔ=16，信号标签 30/30 可生成、「其他」计 0 不猜）+ 6C 混合分路径新 `S_chan` 规则表（010.md §9：末笔 ±12、zs_position above+8/in+2/below−8、老缓存回退 in_zs+5、日周 ±8、买卖点 ±10、背驰 ∓10、夹紧 [0,100]；**权重 0.55/0.25/0.20 不动**）。`RULE_VER_CHAN=mystery-0.10.0-chan` 仅分开路径（缓存键/输出 rule_ver 按 mix 选，分关仍 1.22.30-compat 原值）；`CzscAdapter.signal_flags` 直调 czsc `_native.call_signal` 4 信号，仅分开路径生成（分关零开销，core 不 import czsc）。实测 sh600036 分关 42.0/分开 51.4 复算一致。AGENTS §2.5 修订落地（a64106b）。回归 149 全过 | ✅ 0.10.0 |
| W30 | 011.md 稳定化（缠论公式与默认开关冻结）：a) W30a DESIGN §6/§11 + README 与 6C 标定表对齐（删「±10/±5/±8 浅规则」旧文案，补「打开 SCORE=1 后 rule_ver=mystery-0.10.0-chan 勿与 1.22.30 金标比绝对值」）；b) W30b `signal_flags` 返回 (bs, div, signals_ok)，分开路径无标签 INFO/异常 WARNING（分关仍零开销），mock 单测 4 项（test_signal_flags.py）；c) W30c 回归 153 全过，分关/分开 rule_ver 实测（000690 分关 40.0=compat/分开 38.4=chan，600036 触发新日志 signals_ok=True），6D 报表列实核（Excel 列全、空 `-`、「未进综合分」标注、排序 Mystery）。d) W30d 换手为运营验收（18:00 cron + 周日铺盘），代码冻结 | ✅ 0.10.1 |
| W31 | 012.md（缠论侧继续冻结）：a) W31b 数据指纹——`MysteryDB.data_fingerprint()`（db_path/kline_max/as_of_max 只读），QA 行第一行固定 `db=… kline_max=… as_of_max=…`，K线滞后/空库/快照表空出 WARN（消灭手动 scan 打到旧库时「0 只快照=治理回退」误判），CLI scan/sync-turnover 启动打同款 `db=` 行；weekly_shares.sh 开始行 echo db=；新增 2 项 tmp-db 单测。b) W31c 18:00+周日验收清单入 012.md，判定逻辑零改动 | ✅ 0.10.2 |
| W32 | 013.md（综合分/缠论继续冻结，只读增量）：a) W32a `docs/theory_index.md` 全书 `##` 级标题 303 条三层归类（金标已覆盖 18/可标签 87/仅心法 198，`scripts/theory_index.py` 可重跑）；b) W32b `mystery/core/turnover_tag.py` 零 IO 纯函数——换手分档 unknown/absorb(3-5)/inflow(8-15)/heavy(≥25)/flee(≥70)/other + 趋势/情绪/混合/未知风格，Excel/HTML/Web 三处只读两列（缺 turn 恒「未知」，不进综合分、不动 chip_low 门）；c) W32c `MysteryDB.sector_coverage_stats()` 行业覆盖进 QA 行（实测自选 97.6%、全市场 90.5%，板块K线滞后单独显示）；d) W32d 换手运营沿用 012 验收。新增 12 项单测 | ✅ 0.10.3 |
| W33 | 数据一致性修复（用户「执行1 2 3」）：a) P0-1 `stock_kline_data` 清洗——备份 `backup_pre_clean_20260916.db`（integrity ok）后 `scripts/clean_kline_dupes.py` 删同日双行 10,206,456 条 + 归一长格式日期 116,471 条（21,553,144→11,346,688 行），清空 analysis_cache/chan_cache；根因=DuckDB 预同步写 Timestamp 带 ` 00:00:00` 后缀，PK 视长/短格式为不同行。b) P0-2 防回潮——`store/db.py` 新增 `_d()` 写入端日期归一，`upsert_kline`/`upsert_kline_many` 全部走它 + 单测 `test_upsert_date_normalized`；「DuckDB/SQLite 复权口径差」实证为双行污染窗口假象（v_daily_qfq factor≈0.997，OHLCV 逐行一致）。c) P1-3 可见性——`AnalysisResult` 新增 `bars_fingerprint`(前8位)/`data_source` 顶层字段（to_dict/缓存还原/缓存命中补齐三路径），Web 详情页头部 caption + 扫描表「指纹」列只读展示 | ✅ 0.10.4 |
| W34 | P0 背驰卖点展示（20260524 版第二章【用缠论的背驰理论寻找不同级别的卖点】，用户「1 2」+「不做分钟级」→ 降级为日/周双级别，零新增存储）：a) `core/bc_resonance.py` 零 IO 纯函数——日+周同向背驰→「日+周共振顶/底背驰」、反向双列、单向单列、无→空（单一实现，四方展示只读调用）；b) `_analyze_chan` 标签生成从「mix 且仅 1d」放宽为「chan 开时 1d+1w」（周线 = 既有 resample 派生，不新增取数路径，遵守双归一），标签随结构进 chan_cache；c) Excel/HTML/Web 扫描列 + 详情页加「背驰共振」展示，**不进 scorer、rule_ver 与冻结规则零改动**（chan_score 背驰分只读日线 divergence，周线标签纯展示）；d) 新增 6 项离线单测，回归 174 全过 | ✅ 0.10.5 |
| W35 | 深度审查复核后的真 P0 修复（外部 review 13 条逐项对源码核实，失实 6 条不采纳；只修属实 3 条，零规则/权重/展示改动）：a) **换手缺失语义**：`Bar.turnover` 默认 0.0→`Optional[float]=None`，`market._turn_opt` 按治理口径 (0,80) 清洗入库行（历史 96.9% 的假 0 → None），`_avg_turnover_20` 跳过 0/None——修复缺数冒充 0 系统性拉低 20 日均换手、污染 chip_low/换手标签（chip_low_unknown 由假阳性转真 unknown）；b) **engine unavailable 不落盘**：`_analyze_chan` 中 czsc 缺装的空结构不再写 chan_cache（当次返回+ERROR 照旧，下次自然重试），杜绝缺装机器把「不可用」固化进共享缓存；c) **chan_cache 随 K 线失效**：`_invalidate_analysis` 同事务追加 `DELETE FROM chan_cache WHERE symbol=?`，堵盘后补洞/回写同日 K 后旧笔/中枢/背驰结构仍被命中的洞（trade_date 键只挡新一天）。新增 9 项离线单测，回归 183 全过 | ✅ 0.10.6 |
| W36 | 审查 P1 三连修（零规则/权重/展示改动）：a) **扫描链禁在线补财务**：`build_market_context/analyze_one_stock` 增 `fill_financial` 参数，scan 进程/线程 worker 与 `daily --watchlist` 批处理传 False（实测库内 ROE 覆盖 5510/5518、watchlist 86 只全命中，逐只外呼纯属浪费限流额度），个股 CLI/Web 详情保持 True 兜底补齐并回填库；缓存键 flags 加 F 位，F=0/F=1 结果互不命中；b) **set_financial 列级合并**：整行 INSERT OR REPLACE → `ON CONFLICT DO UPDATE SET col=COALESCE(excluded.col, col)`，部分列 upsert 不再把 net_profit/eps_ttm/divid_cash 洗成 NULL；c) **bars_fingerprint 加重**：末根 3 值+根数 → 首根 dt + 中间根 close + 末根 dt/close/volume + volume 校验和 + 根数，堵换源重刷/中段补洞指纹不变的脏缓存命中。新增 6 项离线单测（含外呼计数守卫），回归 189 全过 | ✅ 0.10.7 |
| W37 | 大盘滤网 P1（**纯展示，不进 scorer、不改 rule_ver**，用户「规则不变只改展示」）：a) **锚选型实证**：候选全A锚 `ths_880008.TI`、中证全指 `000985.SH`、`000510.SH`、`932000.CSI` 经 fuyao index-historical 实测全部 **0 条**（对照组 000001.SH 14 条正常）；库内 sector_kline 也无任何 8800 系行——原设想「880008 走 sector 渠道落库」无数据源支撑，降级为**双锚近似全市场：上证 000001.SH + 深证成指 399311.SZ**（深市覆盖；**注：399311 实为国证1000，显示名已于 W41 更正**），两者都走既有 `MarketDataClient.fetch_index` 归一通道（会话缓存，每进程一次降级链），零旁路取数；b) `core/market_env.py` 纯函数零 IO——`anchor_env`（收盘/MA250/站年线/多头顺次排列 MA5>MA20>MA60>MA250/20日涨跌，<250 根→全 None 诚实 unknown）+ `market_env` 三态（全部站线+多头→多头；任一破线→警示；否则震荡；缺锚→大盘未知）；c) 展示接线四方只读同源：`daily`/`scan --report` QA 行追加 `[大盘滤网]` 摘要（Excel/HTML 多行 QA 机制已支持）、Web 扫描页 caption（10 分钟缓存）；大盘态**不进个股 payload/缓存**（避免缓存命中返回过期大盘，现算+会话缓存）。实测 2026-09-16：上证 3885 站年线非多头 / 深成指 4863 破年线 → verdict 警示。新增 6 项离线单测，回归 195 全过 | ✅ 0.10.8 |
| W38 | **环境变量集中控制收口**（用户原则：所有环境变量集中在 `~/.stockrc`，所有进程必须导入）：a) `mystery/config.py` 导入时 `load_stockrc()` 自动解析 `~/.stockrc` 的 `export` 行以 **setdefault** 语义注入 `os.environ`（已有 env 优先、显式注入不被覆盖；文件缺失静默跳过；值去外层引号）——裸环境启动的 Python（含被 cron/systemd 直接 `python -m` 拉起、未 source rc 的路径）从此零配置即可拿到全套变量，`load_config()` 的 `${VAR}` 展开不再依赖外部 shell。b) **修 systemd 分叉**：`czsc-mi-web.service` 原 `Environment=` 硬编码整套且 `TDX_VIPDOC_DIR` 指向不存在的 `/home/ai/ai_runner/stock/data/tdx_vipdoc`（与 `.stockrc` 的 `/mnt/new_tdx/vipdoc` 冲突）——删全部硬编码，改 `ExecStart=/bin/bash -c 'set -a; source ~/.stockrc; set +a; exec …'` 单一事实源；缠论双开关 `MYSTERY_CHAN_ENABLED/SCORE` 从 systemd 收编进 `.stockrc`。c) 8 个 shell 脚本（daily_feishu/daily_pipeline/weekly_shares/daily_report/start_web + calibrate_chan.py 等）此前已 `source .stockrc`，纳入回归。验证：`env -i` 裸环境 import `mystery.config` 后 `MYSTERY_DB_PATH`/`MYSTERY_CHAN_*` 全部到位；Web restart 后进程 `/proc/<pid>/environ` 含 5+ 关键变量、HTTPS 200。新增 3 项离线单测（subprocess 裸环境/setdefault 优先/缺文件静默），回归 198 全过 | ✅ 0.10.9 |
| W39 | **板块指数日K同步链路 + date_ms 时区错位修复**（sector_kline 停更排查引出）：a) **停更根因**：sector_kline 历史上只有读路径没有写路径（无 cron 维护），上游 fuyao index-historical 数据正常（881101 实测到 2026-09-16）；b) **归一同步链路**：`MysteryDB.upsert_sector_kline()`（唯一写入口，UPSERT 幂等）+ `services.sync_sector_kline()`（增量：库内断点前扩 days 重拉，走 `ThsClient.get_index_daily` 归一通道，零旁路 HTTP）+ CLI `sector-sync-kline`（`--full-since` 重建模式：先 `clear_sector_kline()` 清错位孤儿行再全量重灌，清单/名称在清空前取好）；c) **重大存量 bug 实证**：fuyao `date_ms` 是**北京时间零点的 epoch**，`pd.to_datetime(ms, unit='ms')` 按 UTC 解释 → **所有 fuyao 通道日期标签整体 -1 天**（prices-historical 探针实测 9-06/9-13 出周日标签；sector_kline 99006/502601=19.7% 周末行、个股 daily 58419 周末行 99.99% 与次日周一价格同源即此坑；修复前后指数 tail 从 9-15 → 9-16）。`ths.py` `get_daily` 在线兜底与 `get_index_daily` 两处统一改 `utc=True → tz_convert('Asia/Shanghai') → tz_localize(None)`；d) **数据修复**：sector_kline 整表备份（sector_kline_backup_w39.db）后 `--full-since 2023-01-01` 全量重灌 688 板块 **599488 行、0 失败、周末行=0**（注意 fuyao 单次窗口 ~900 条截断：2021 起 0 条、2023-01 起 899 条封顶）；个股 daily 周末漂移重复行 58419 删除（整行先备份 removed_daily_weekend，仅删有次日邻居者，8 行孤儿保留待甄别；monthly/weekly 周末标签属正常不碰）；e) **接入每日管线**：daily_pipeline.sh 1/5→5/5 重排，新增 `sector-sync-kline --days 15`（失败不阻塞，SECTOR_OK 写 pipeline_status.json）。缓存影响：fuyao 兜底渠道占比小，analysis_cache 按 bars_fingerprint 键控次日自然重算。新增 7 项离线单测（重建/增量/清单守卫），回归 205 全过 | ✅ 0.10.10 |
| W40 | **飞书日报接入大盘滤网 + 指数行数据修复（W39 收尾）**：a) `scripts/feishu_notify.py` 日报正文第二行后插入 `[大盘滤网]` 行，复用 `market_env_summary/market_env_line` 单一实现走 fetch_index 归一通道（零旁路取数，失败 print 跳过不阻塞发送），补齐 W37 四方展示最后一方；b) **W39 后续数据修复**：date_ms 漂移经 fetch_index 在线回写同样污染 `stock_kline_data` 指数行——`sh.000001` 2015-2025 初混入平安银行股价值（早期代码归一串写）+2023-09 后 575/588 行 -1 漂移、`sz.399311` 574/588 漂移、`sz.399001/06` 值净但停更三周；三步制修复：3279 行备份 index_rows_backup_w39.db（行数断言守卫）→ DELETE → 走归一 fetch_index 重灌，终验 4 指数至 9-16、周末行=0、逐值对上上游；c) analysis_cache(92)/chan_cache(184) 经用户授权清空（删前 jsonl 留档 + 前后计数断言）；d) sector-sync-kline 实跑增量 686/688（2 板块上游真无数据，空返回属正常兜底），sector_kline 终态 599488 行/688 板块/周末行=0 | ✅ 0.10.11 |
| W41 | **外部深度审查复核 + 当天三修（零规则语义改动）**：外部 review 18 条逐条对源码核实——**15 条实锤**；2 条修正口径（#2 `_avg_turnover_20` 上界：`Bar.turnover` 构造时已过 `_turn_opt`，实际暴露面小，属口径一致性加固而非 P0 污染；#6 AnalysisCache get/put **均有 try/finally close，无连接泄漏**，真问题只剩绕过 `db._lock`，降 P2）；#1 改法有实证分歧：399001 上游停更三周（W39 实测），**不能换码只能改名**。本轮落地三件：a) `market_env.ANCHORS` 第二锚显示名「深证成指」→**「国证1000」**（399311.SZ 实为国证1000；docstring/analyze 说明/DESIGN W37 行同步纠偏），四方展示（CLI/Web/Excel-HTML/飞书）随常量自动纠正；b) `_avg_turnover_20` 显式 `0 < f < 80`（与治理口径同源，防旁路构造 Bar 带脏值进均值）；c) `data_fingerprint` 补 `try/finally: conn.close()`（全文件唯一漏点，WAL 下防句柄堆积）。新增 `tests/test_w41_review_fixes.py` 3 项（锚名断言/turn>80 与 80 边界剔除/指纹连接关闭 spy），回归 **208 全过**（205+3）。**同日第二批（本周项收口）**：d) Web 图缓存 `_plot_cache`/`_lightweight_cache` 键加 `data_ver`（详情页传 `trade_date|指纹前8`，与分数同源换代）+ `ttl=3600`，堵「盘后 sync 出新 K、进程不重启永远画旧中枢」与「分和图对不上」；e) 飞书 `feishu_notify.py`：`_send` 失败 → **exit 1**（cron 不再永远绿；未配置 webhook 仍按文档语义跳过），`MYSTERY_DB_PATH` 显式配置但文件不存在 → exit 1（防静默建空库报成功），job 选取改**优先当日 watchlist**（旧 `ORDER BY id DESC LIMIT 1` 不分类型会让全市场扫描后 Top8 变自选）；f) `daily_pipeline.sh` 开头 `export TZ=Asia/Shanghai`（`sync-turnover --date "$(date '+%F')"` 防 UTC 机器错一天）；g) **代码归一**：`db._dot` 复制的正则/推断分支删除，改为委托 `codes.normalize_symbol`（保留宽容回退：解析失败原样大写），同时 **BJ 号段补全 43/83/87**（旧只认 92，430/83x/87x 无前缀被误标 SZ → 扶摇/tdx 全链路错码；显式前缀仍优先于号段推断）；h) 删 `config.yaml` scoring 死配置段（留注释指路 scorer.py）；i) `make_cache_key` docstring 补 F 位；j) 负缓存 `_EMPTY_TTL` 1800→600s。测试增至 **209 全过**（+BJ 号段/归一/回退断言）。未修清单（下轮）：bs 标签先到先得、RSI=SMA 口径与缺数当 0、日 K close 缺失填 0（改动大需金标对拍）、AnalysisCache 绕 db._lock、两套 MACD 图注、周线「含未完成周」标题标注。**同日第三批（零语义风险项收口）**：k) `AnalysisCache` get/put/invalidate 整段入 `db._lock`（RLock 可重入，上层持锁不死锁；锁保护完整事务而非仅取连接，WAL 下与 upsert_kline 串行）；l) 缠论图标题加双注记——「MACD: czsc 口径（首值种子+柱×2），与规则分口径不同」（#10 不强行对齐、只标口径）+ 周/月图「含未完成周/月」（#12）；m) `analyze._warn_once`（模块级去重，每进程一次）：大盘锚/指数/行业获取失败、财务在线补齐失败从 debug 升级 warning（#18，生产 WARNING 级下管线日志可见环境级故障）；n) `scan._warn_fail_rate`：失败率>2% 且样本≥20 → warning（进程/线程池两条路径）。新增 4 项测试（锁 spy/一次性告警/失败率阈值/图标题断言），回归 **213 全过**。剩余（需用户定口径或金标对拍）：bs 标签优先级、RSI 口径与缺数当 0、缺 close 丢棒。**同日第四批（定口径三项收口，v0.10.13）**：o) **#9 bs 标签**改「三函数全收集候选 → 三>二>一 优先级」（czsc `call_signal` 返回快照值、Signal 无时间字段，无法按日期取最近，结构次序即时间次序等价物；`chan_score` 对一/二/三买卖统一 ±10，同向换档零分差，仅罕见「一买+三卖」混杂翻转符号且只作用 chan mix 路径=生产默认关）；p) **#4 缺 close 丢棒**：`_df_to_series` OHLC 任一 NaN/非数值→丢该根+warning（先侦查：生产库 close/open/high/low NULL或0 **全为 0 行**，纯在线源加固、零现库漂移；volume/amount 缺仍填 0——停牌行本就 0 量，amount NULL/0 合计 975 万行（约 86%）属数据源常态不碰）；q) **#11 RSI**：`calculate_rsi` 加 docstring 锁口径（SMA 均值版与 1.22.30 金标同源，改 Wilder 须升 rule_ver 重对金标——保持不改公式）；核查发现「缺数当 0」在唯一消费点 checklist 已有 `pd.notna` 双守卫（rsi_now/rsi_5ago），review 的「新股被当超卖」不成立（新股走 len<6 的「RSI数据不足」分支），只补缺数路径的详情标注「RSI缺失（数据不足，不按0处理）」。**自查纠错**：#11 首版误加 `dropna().tail(80)` 想「源头收口」——pandas 列赋值按 index 对齐，赋回照样落 NaN 无效，且误删临时列清理语句、注释凭空发明「W24 历史限制」，已回退为仅 docstring。金标对拍（管线 env）：sz000001 新代码 18.0 vs gold 49.0 不一致，**git stash 基线对拍同 18.0=行情漂移非回归**，三票三路径 max_diff 全 0。回归 **216 全过**（+优先级/丢棒/RSI缺失 3 项） | ✅ 0.10.13 |
| W42 | **CI 中断修复（v0.10.14）**：GitHub Actions 自 run15（`7ec2c64`, 08-30）起连续 54 次全挂——根因：该提交新增 `tests/test_web_pages_smoke.py` 顶层 `from streamlit.testing.v1 import AppTest`，而 CI 只装 `.[dev]`（无 streamlit）→ 收集期 ImportError（3.10 Failed 18s + fail-fast Cancel 3.11），与 W41 各批代码改动无关（job 明细：install success、test step failure）。修复：a) 该文件 `pytestmark = integration` + `pytest.importorskip("streamlit.testing.v1")` 双保险（单加标记不够——标记只挡运行不挡收集期 import）+ web app 符号改 `_app_mod()` 延迟导入；b) 次生雷预防：`test_w38_stockrc` 裸环境 subprocess 断言 `~/.stockrc` 注入，CI runner 无此文件 → 加 isfile skip 守卫；c) 依赖本机 sibling Financial-API 的 `test_cli_default_ths_env` 本已有 isdir skip 无需动。默认离线集 216→**207 passed**（9 个 web 冒烟转入 integration 池），本机 `-m integration` 该池 9/9 过 | ✅ 0.10.14 |
| W42b | **Web 访问鉴权（v0.10.15）**：服务直接暴露 18501 于公网（HTTPS 自签 cert），无任何认证。新增应用层登录门 `mystery/apps/web/auth.py`：凭据 PBKDF2-HMAC-SHA256(20万迭代)+随机 salt 存 `~/.config/czsc_mi/web_auth.json`（chmod 600，仿 feishu_webhook 文件先例，不进 git）；**文件存在即启用**，缺失或 `MYSTERY_WEB_AUTH=0` 即关闭（CI/integration 冒烟零影响）；会话态 `st.session_state["_auth_ok"]`（同连接 rerun 不掉线，刷新需重登）；连错 8 次锁 60 秒；密码 <8 位拒写。管理入口 `scripts/web_auth_init.py`（getpass 交互 / `--password-env` 非交互）。`main()` 首行 `require_login() or st.stop()`，未登录零业务渲染。测试：离线 6 测（哈希往返/坏凭据/env 关闭/init 端到端 600 权限），AppTest 实境三验（拦截出登录页/错密码拒/对密码放行导航渲染）；离线集 207→**213 passed**，CI 裸环境 186 passed+7 skip | ✅ 0.10.15 |
| W42c | **跨标签页免重登（v0.10.16）**：鉴权上线后「扫描结果→详情」LinkColumn 新标签=全新 session，又要求输密码（session_state 不跨标签）。方案：详情链接内嵌 HMAC 签名 token `&at=<exp>.<sig32>`（密钥 sha256("czsc_mi_auth_token:"+凭据hash)，不可反推密码；7 天时效；require_login 验签通过即放行并 `del query_params["at"]` 摘除地址栏 token）。已知暴露面：token 留在浏览器历史/新标签首帧 URL——本机池内网个人站，接受（DESIGN 记录）。裸模式守卫：`st.runtime.exists()` False 时放行（pytest 里 import app 会残留 form 上下文炸掉后续 AppTest，实测踩坑）。冒烟适配：_make 预置 `_auth_ok`、详情链接断言改前缀+`&at=` 与鉴权开关一致性断言。验证：token 单测 8 全过（签发/篡改/过期/伪造拒绝），AppTest 四场景（链接内嵌有效 token/带 token 免登录/无 token 拦截/伪造拒绝），integration 9/9，离线 207→**215**，CI 裸环境 188+7skip | ✅ 0.10.16 |
| W43 | **假 0 换手治理收口（v0.10.17）**：实测全库 `turn=0 且 volume>0` 历史行 1096 万（baostock/DuckDB 缺数以 0 填充），QA 口径 `turn IS NOT NULL` 把假 0 算「有值」（近 20 日覆盖率虚高至 99%），ffill 拿假 0 当锚点传播 15864 行。四件套：①写端 `db._t()`（0<t<80 有效，否则 NULL→COALESCE 保旧值）接入 upsert_kline/upsert_kline_many 防回潮；②ffill 锚点口径同源（sync_turnover._ok）；③turnover_coverage/turnover_qa_stats 诚实化（假 0 不算覆盖/已填）；④scripts/clean_turn_zeroes.py 存量清洗（UPDATE→NULL 与读端 _turn_opt 语义等价，无信息损失，dry-run 实测 10960565 行）。规则层本已防假 0（_turn_opt/_avg_turnover_20 跳 0），本次改动不改任何打分/标签/阈值语义。回归 tests/test_w43_turn_zero_guard.py 4 项。|
| W44 | **output_dir() 配置回退修复（v0.10.18）**：`config.output_dir()` 裸调用时 docstring 承诺的 config report.output_dir 回退从未生效（`cfg or {}`），直接落到不存在的 `<repo>/output` → weekly_shares 铺盘成功后写状态崩溃 exit 1、日报页脚 pipeline/铺盘验收两行长期静默缺失。修复为 cfg 省略时 `load_config()`；env 覆盖优先级不变。配套：全市场股本铺盘实跑成功（89→5547/5559 只，快照 as_of=2026-09-17），为 calc_float 换手回填补齐数据源。回归 219 passed。 |
| W45 | **baostock 历史换手回填 + 日K 2000 条滚动上限（v0.10.19）**：① `scripts/backfill_turn_baostock.py` 用 baostock 日K `turn` 真值回填 NULL 换手（按 query_stock_basic type='1' 过滤指数防污染；断点续跑 ckpt；3-worker 并发+错峰登录重登，实测服务端上限 ~3 会话；update 用 `date=?` 精确匹配命中 PK 索引，替代 substr 全表扫提速 190 倍）。范围按用户指令收窄至近一年（2025-09-17 起）：3090 票 / 740832 行 / 18.3min；近30日有效换手覆盖 0.42%→**94.9%**，近1年 94.3%。② 每票日K最多 2000 条滚动替换（用户指令）：`db._prune_daily()` 挂 upsert_kline/upsert_kline_many 同事务钩子（仅 daily；MYSTERY_DAILY_K_MAX_ROWS 可关），`scripts/prune_daily_kline.py` 存量剪除实跑 3284 票/1253427 行（0.7min，备份→apply→验收 0 超限→VACUUM 回收磁盘）。回归 223 passed。 |
| W46 | **DuckDB 预同步双代码格式孤儿行修复（v0.10.20）**：`upsert_kline_many` 旧版 `code_col='thscode'` 路径裸 `str(code)` 写库（W12b 起潜伏），DuckDB 增量同步把 `600000.SH` 后缀原样落库，与读端 `sh.600000` 点格式错位——`kline_last_date` 永远看不到后缀行 → 2317 只 .SH + 2898 只 .SZ 每天被重拉重插成孤儿副本（点格式行停在 09-11，分析读到旧数据）。修复三层：① 写端新增 `_dbcode()`（复用 codes.db_code_of，非法码宽容回退原样小写，与 `_dot` 对称语义）接入 `upsert_kline_many`；② `scripts/merge_suffix_codes.py` 存量合并（幂等；冲突行以 suffix 更新鲜价格覆盖 + turn/pctChg COALESCE、无冲突改码迁入、先备份独立库再合并再删；实跑 25972 行并入，验收 后缀残留=0 重复=0）；③ merge 使超限票回潮后重跑 `_prune_daily` 同款重剪（1296+1911 票）并失效受影响 5215 票两套缓存（symbol=点后大写格式）。教训：**存量修复首轮探测 `GROUP BY code ORDER BY COUNT DESC LIMIT` 只见到 .SH 漏了 .SZ——按格式清理前必须先 `GLOB` 全后缀模式点验数量，勿以首屏样本定范围**。回归 226 passed（+3 `tests/test_w46_code_format_unify.py`）。**v0.10.21 防回潮**：`data_fingerprint` 新增 `suffix_orphans` 哨兵（`GLOB '*.[A-Z][A-Z]'`，点格式小写不误报），两处 QA 指纹行展示 + 非 0 时 WARN 查 `_dbcode` 归一/外部直写；全库 16 表格式扫描甄别：float_share_snapshot.thscode / scan_results.symbol 本为后缀设计列（读写一致），sector `.TI` 为已知混合约定，均非污染。 |
| W47 | **外部 review 逐条核实修复（v0.10.22）**：对第二份全仓 review 的 16 条先对码甄别再修。**采纳 4**：① `_avg_turnover_20` 加有效根数门槛（<MYSTERY_TURNOVER_20_MIN_VALID 默认 15 → None 走 chip_low_unknown，防 W43 洗假 0 后残值均值误打低换手）；② `_result_from_payload` 只取 MysteryBreakdown 已知字段（未知键不再 TypeError 致整池静默重算）；③ 管线降级报告醒目标注（cli 页脚+飞书：任一步 fail → 「⚠️DEGRADED 管线降级」，全部 ok 也明示）；④ `combine` 参数 chan_enabled→**mix_enabled** 改名（生产默认结构开/混合分关，旧名易误导传错致金标分变混合分）+ chan_score 背驰改精确匹配。**驳回 3（有码为证）**：量比含当日非漂移（金标旧仓 momentum_indicators.py:25 同式，注释钉死勿"修正"）；fork 继承 DB 连接不成立（MysteryDB 每次 _connect() 短连接，无常驻 self._conn）；sector .TI/thscode/symbol 后缀列为设计格式。挂账（P1/P2 未动）：Web ?at= 不绑 user/nonce、400 段无前缀码猜 BJ、ME/W resample 非交易日历、volume 量纲未入模型、主力资金文案、docs/006-008 旧计划口吻。回归 231 passed（+5 `tests/test_w47_review_fixes.py`，W35/W41 小样本测试显式降门槛保语义）。 |
| W48 | **W47 挂账消化 + 收尾（v0.10.23）**：① Web `?at=` token 加固为三代格式 `<exp>.<nonce>.<sig>`，签名负载绑 用户名+nonce（改口令→hash 变→旧 token 全量吊销；旧两段格式 verify 直接拒收），默认时效 7 天→**24h**；失败限速从 session_state 改**文件级** `~/.config/czsc_mi/web_auth_fails.json`（chmod 600，坏文件视为干净、写盘失败不阻塞登录），换标签页重置限速的洞闭合；用户名比较 `==` 改 `hmac.compare_digest`。② `normalize_symbol` 对无前缀 400/410/420（老三板）**raise ValueError 拒猜**（带显式前缀仍前缀优先；生产库该段存量=0 已核实）+ test_codes 补拒猜/BJ 号段断言。③ docs/006-008 加「已执行完毕、历史存档」状态头，消除旧计划口吻。④ CI 矩阵补 **3.12**（本机 venv 即 3.12，原先两版本从未覆盖生产解释器）。**新驳回（有码为证）**：review P1#8「周线 W 非交易日历」不成立——`market._RULE` 本就是 `W-FRI`/`ME`，与金标旧仓 kline_resampler 同规则（含 use_trading_calendar 可选开关），改日历对齐=单方面打偏周/月结构。仍未动挂账：volume 手/股量纲入 Bar 模型（展示层无消费方，改动波及指纹/缓存语义，收益零）、「主力资金连续流入」文案重命名（checklist 键为金标契约字面值，改名会打偏 8 项计数展示映射，维持键名+详情行「近3日N日上涨」已足够诚实）、`suffix_orphans>0` cron 硬失败（当前 QA WARN 已可见，硬失败需先观察一周误报率）。回归 233 passed（231 基线 + 新增 test_normalize_bj_and_laoban_refuse、test_fail_state_file_roundtrip）。 |
| W49 | **sync 写入端互斥 + 任务进度心跳（v0.10.24）**：用户要求「sync 写入端互斥，如有相同任务正在运行不要新开、提示已有任务进行中；定时任务也在网页显示进度」。新增统一模块 `mystery/services/task_lock.py`：① `hold_task_lock(db_path, name)`——`<db>.<name>.lock` 非阻塞 flock，被占 raise `TaskBusyError`（消息含持有者 pid+任务名），跨进程互斥覆盖 scan/sync/sector_kline/shares/turnover 全部写库通道；同进程重入由调用方拆 `_impl` 规避（sync_shares_from_adjustments 改调 `_sync_shares_impl`，否则二次 LOCK_EX 自死锁）。② `report_progress/clear_progress`——心跳合并写 `<db>.tasks.json`（原子替换，label 缺省保留旧值）；`running_tasks(db_path)` 读端按 PID 存活过滤（psutil 可选，无则 /proc 回退）+ 陈旧（>6h 无更新）剔除。③ 接入：sync_market（'sync'，total=len(codes)×len(periods)，**循环顶部上报**保 continue/跳过分支不漏心跳）、sync_sector_kline（'sector_kline'）、sync_shares（'shares'，批循环心跳）、sync_turnover（'turnover'，逐行 UPDATE 与 scan 并发正是 WAL 重建风暴来源）、scan_market（'scan'，包装 _scan_market_impl 的 progress_cb，Web/cron 可见）。④ CLI 入口统一捕获 TaskBusyError → 打印「已有任务进行中（持有者 pid…），本命令退出」并以 exit code 3 结束（daily_pipeline.sh 据此标 DEGRADED 不重复拉库）。⑤ Web view_system 新增「运行中的写库任务」表（任务/进度/时间戳，running_tasks 单一实现）。自测：跨进程互斥（子进程持锁→父进程 raise+pid）、心跳读写、陈旧剔除均过。 |
| W50 | **日线背驰判断修复 + 展示（v0.10.24）**：用户要求「扫描结果和个股分析详情增加日线背驰判断」。排查发现 W34 背驰链路（`signal_flags`→`chan[freq].divergence`→共振标签）**自上线恒空**——根因：czsc 1.0.1 的 `tas_macd_bc_V230803` 实测（500 票快照 + 40 票滚动回放 12000 行）只输出 其他/多头/空头，**从不输出 顶背驰/底背驰**，全库 11132 条 chan_cache 无一非空即此证。修复：`czsc_adapter.signal_flags` 换用 `tas_macd_bc_V240307`（params 模板 req 空参，实测 200 票 34 票出背驰，value 形态 `顶/底背驰_第N次_任意_0`），保留 V230803 作 ValueError 回退；docstring/测试 mock 同步更新。展示：① Web 扫描结果表新增「日线背驰」列（读 payload `chan.1d.divergence`，不重算，与「背驰共振」列并存）；② 个股详情页缠论区块加「**日线背驰：顶/底背驰（含第N次）**」显式行（原仅共振行隐含）。端到端实测：sz.000009 日线底背驰（缓存路径与重算路径均出）、sh.600519 周线顶背驰，bc_resonance 标签正确。测试 mock 名更新后 test_signal_flags 5 过；离线回归通过。 |
| W51 | **主升阶段识别 + VAP-ATR 突破质量（v0.10.24）**：新增 `mystery/core/stage.py`：阶段识别 `classify_stage`（吸筹/洗盘/拉升/派发/震荡/未知）综合 价趋(t20/t5/t60)、量趋(vol_trend)、振幅(amp20)、筹码峰位移(POC20 vs POC60 相对位移) 由 `_decide_stage` 判定并给 `stage_confidence`；突破质量 `breakout_quality`/`_eval_breakout` 基于 VAP-ATR 全序列 `is_breakout`（platform_upper 突破 + 非一字板）与上轨支撑 分为 回踩确认/假突破/直接突破/无，`analyze_stage` 合并二者；`compute_vap_series` 复用 platform POC 序列，纯函数零 IO。新增 `mystery/core/scan_signals.py`：`classify(d)` 归并高信噪比信号维度——`true_resonance`(真三振)、`vap_atr`(映射 `mystery.vap_atr`/`platform` 已有突破字段，不重算 POC)、`chip_low`(缩量<2% 且低位，含 `chip_low_unknown`/`chip_quiet` 防 unknown 当 True)、`bull_engulf`/`gap_up`/`gap_breakout`/`gap_continuation`/`gap_exhaustion`/`low_ground_volume`(直接读 `mystery.signal` 布尔/类型字段，不 fetch_bars/不重算)；`filter_by_signal` 供 CLI/Web 信号过滤，纯函数只吃 to_dict()。接线：经 pipeline/models 进扫描 payload；Web `app.py` 扫描表新增信号过滤(真三振/VAP-ATR突破/筹码低位/回踩确认突破/假突破)，详情页新增「阶段识别 + 突破质量」显式区块(回踩确认/假突破带进/退场提示)；`html_report`/`excel_report` 经 platform/vap_atr 引用接入；`cli.py` 复用过滤。依赖 `mystery/core/platform.py` 的 `calculate_adaptive_lookback`/`calculate_adaptive_vap_atr`/`analyze_adaptive_platform`。RULE_VER 未变(纯新增展示/信号维度，不改打分/阈值/规则语义)。测试：`tests/test_stage.py` + `tests/test_scan_signals.py` 共 30 项通过；本轮修 `platform.py:96` `~bool` 取反的 pandas DeprecationWarning(90 次→0，改 `.eq(False)`)。 | ✅ 0.10.24 |
| W52 | **suffix_orphans 可配置硬失败开关（W48 收口）**：`mystery/apps/cli.py` 新增 `_suffix_orphans_hard_fail()`，在 `_cmd_scan`/`_cmd_daily` 末尾挂接。默认（未设 `MYSTERY_SUFFIX_ORPHANS_FAIL`）仅 QA WARN，不打断 cron；设 `MYSTERY_SUFFIX_ORPHANS_FAIL=1` 时若 `data_fingerprint().suffix_orphans>0` 则返回退出码 4（区别于 1=异常、3=TaskBusy），`daily_pipeline.sh` 第 5 步 `scan --watchlist --report` 在 `set -e` 下据此中断并告警。指纹读取异常降级为 0。测试 `tests/test_cli_suffix_orphans_fail.py` 5 项锁定三态。 | ✅ 0.10.24 |
| W53 | **P2-3 大模块拆分落地（db.py + app.py）收口与测试隔离修复**：`mystery/store/db.py` 改为 6 个业务 RepoMixin 多重继承（`MysteryDB(KlineRepoMixin, ShareRepoMixin, ScanRepoMixin, SectorRepoMixin, AnalysisRepoMixin, MetaRepoMixin)`），拆出 `mystery/store/_repos/`（_base/_helpers/kline_repo/share_repo/scan_repo/sector_repo/analysis_repo/meta_repo）。`mystery/apps/web/app.py` 退化为仅保留 import 块 + `from .views.* import *` + `main()`，视图逻辑拆入 `mystery/apps/web/views/`（components/stock/scan/sector/system）。收口阶段修复两处遗漏：① 拆分时 `_scan_table_data` 迁入 `views/scan.py`，但随附模块级常量 `_YEARLINE_DISP`/`_MAINWAVE_DISP` 漏迁，导致 `test_board_column` NameError，已补回 scan.py；② P2-2 测试的 `_patch_db` 用裸模块赋值替换 `MysteryDB` 且未还原，桩泄漏到同会话后续用例，使 `MysteryDB(db_path=...)` 撞上无参 lambda 报 TypeError（w39/w41/w43/w45/turnover_tag 共 11 项），改为 pytest fixture 并在用例结束还原 `dbmod.MysteryDB`，泄漏消除。全量 `pytest tests/` 332 passed, 15 deselected，0 失败。 | ✅ 0.10.24 |
| W54 | **P2-4 写入路径向量化精修（_repos 层）**：拆分后生成的 `mystery/store/_repos/kline_repo.py`、`sector_repo.py` 仍残留 `iterrows` 逐行构建/逐行 `execute`，延续 P2-1 向量化思路收口。改动：`upsert_kline` 由逐行 `conn.execute` 改为向量化提取 + 单条 `executemany`（与 `upsert_kline_many` 共用 `_UPSERT_KLINE_SQL` 常量与 `_build_kline_rows` 辅助）；`upsert_kline_many`、`upsert_sector_kline` 的 `for _,r in df.iterrows()` 构建参数列表改为 `.values` + `zip` 向量化。语义零回归：构建用 `.values` 保留 numpy 标量，使 `_f/_t/_d` 的 NaN/假0 归一与原 `r.get()` 一致；缺失列按 `None` 兜底（等价 `r.get(col)` 返回 `None` → 写 NULL）；`turn<=0` 假0 仍经 `_t()` 归一为 `None` 走 COALESCE 保旧值。新增 `tests/test_kline_repo.py`、`tests/test_sector_repo.py`（共 9 项，覆盖中文列→英文列归一、NaN/缺列兜底、回读一致性、`turn` COALESCE 保旧值）。性能基准 `bench_kline.py`（5000 行）：单票 `upsert_kline` NEW=198ms vs OLD=1397ms ≈ **7.0x**，多票 `upsert_kline_many` NEW=260ms vs OLD=1441ms ≈ **5.6x**。全量 `pytest tests/`：341 passed, 0 failed。 | ✅ 0.10.25 |
| W55 | **P2-5 缓存失效路径微优化 + 全层优化前沿核查**：`mystery/store/_repos/_helpers.py` 的 `_invalidate_analysis(conn, codes)` 原先对 `codes` 做两次 `_dot` 归一（两条 `DELETE` 各一次 list-comp），改为归一一次、两条 DELETE 复用同一参数列表，省掉多票批量写入热路径近半的 `_dot`/`normalize_symbol` Python 开销，行为不变（删除的 symbol 集合一致）。新增 `tests/test_invalidate_analysis.py`（3 项：两表失效语义、空列表 no-op、`_dot` 单次归一，用内存 sqlite 锁定）。全量 `pytest tests/`：353 passed, 0 failed。本轮并行侦察确认数据层已成熟：索引完善（`stock_kline_data` 有 PK+`idx_kline_fast_query`）、写入已向量化（P2-1/P2-4，单票 7.0x/多票 5.6x）、`analyze_one_stock` 走带 K线指纹键的 `AnalysisCache` + 同事务失效、Web 视图 plot/lightweight/session-xlsx 均有缓存、安全面 0 处 eval/exec/shell=True/裸 except/f-string 拼 SQL。剩余项均边际需谨慎：`schema.sql:50` 的 `mystery_analysis_cache` 为从未被代码引用的孤儿死表（真实 `analysis_cache` 由迁移 002 创建）、单票 `upsert_kline` 单票提交是写入模型固有行为（批量应走 `upsert_kline_many`）、死代码清理需全量审计。结论：安全高收益优化点已基本摘完，后续建议转向死代码专项审计或行为回归测试补全。 | ✅ 0.10.25 |
| W56 | **死代码专项审计与清理**：用 vulture 全包扫描（min-confidence 60），逐个人工核实剔除误报（如 `@st.cache_data` 缓存键参数 `data_ver`、`get_index` 的 `is_index` 形参、各动态引用方法），最终移除 6 个零引用函数/类与 1 个未用导入：`mystery/core/indicators.py` 的 `calculate_ema`、`mystery/core/patterns.py` 的 `recognize_patterns`（薄包装）、`mystery/core/platform.py` 的 `cns_adaptive_vap_atr`（薄包装）、`mystery/core/resonance.py` 的 `industry_trend_from_kline` 与 `ResonanceAnalyzer`（兼容门面类）、`mystery/store/_repos/sector_repo.py` 的 `upsert_sector_meta`；`mystery/core/turnover.py` 移除未用的 `Iterable` 导入。vulture 报的未用属性/局部变量（dataclass 字段、动态读取、装饰器注册等）因有运行时用途或公开 API 风险，未改动。全量 `pytest tests/` 仍 353 passed, 0 failed，行为零回归。 | ✅ 0.10.25 |
| W57 | **行为回归测试补全（_repos 读路径）**：针对拆分后测试薄弱的读路径新增 3 个测试文件共 12 项，锁定拆分与优化后行为不退化——`tests/test_share_repo.py`（float_share_snapshot 往返、NULL 归一、as_of 时间窗取最新、批量 upsert、缺失返回 None）、`tests/test_meta_repo.py`（stock_industry_info 证券列表 stock_only 过滤、股票名读取、data_fingerprint K线末日/股本快照指纹聚合）、`tests/test_scan_repo.py`（null_turn_rows 缺口捕获、set_turn 仅填空绝不覆盖已有值、turnover_coverage 覆盖率）。全部用临时 SQLite 隔离。全量 `pytest tests/` 升至 365 passed, 0 failed。 | ✅ 0.10.26 |
| W58 | **数据质量审计工具（非破坏性）**：新增 `mystery/store/audit.py` 的 `audit_kline(db_path, period)`，对 `stock_kline_data` 做纯只读质量巡检——重复主键（按日聚合）、空/非正收盘价、OHLC 逻辑错误（high<low 等）、量>0 但额缺失、交易日跳空(>7天)，返回统计与样本，不执行任何写操作。在 `mystery/apps/cli.py` 接入只读子命令 `czsc-mi audit --period --json --verbose`，便于定期/CI 巡检（不改变既有写入行为）。新增 `tests/test_audit.py`（2 项：异常检出 + 干净数据 0 异常）。全量 `pytest tests/` 升至 367 passed, 0 failed。 | ✅ 0.10.27 |
| W59 | **孤儿死表清理（schema 层级）**：全库 grep 确认 `mystery_analysis_cache` 零业务引用（真实分析结果缓存为 `analysis_cache`，由迁移 002 创建）。采用可审计、幂等、可回滚方案——`schema.sql` 删除历史 `CREATE TABLE` 定义（新库不再建）、新增幂等迁移 `migrations/004_drop_orphan_analysis_cache.sql`（`DROP TABLE IF EXISTS`，可重复执行自动清理旧库）、清理 `tests/test_store_upsert.py` 两处残留引用、同步 `test_store_migrations.py` 的 `MIG_FILES`（补 004）修复新增迁移后的断言。全量 `pytest tests/` 仍 358 passed, 15 deselected。 | ✅ 0.10.27 |
| W60 | **scan_results 批量写入（executemany）**：`_write_scan_batch` / `_append_scan_results` 原用 Python `for` 循环逐行 `conn.execute(INSERT)`，全市场 5000+ 票 = 数千次 INSERT 往返（与 P2-4 已优化的逐行写入同源问题）。改为先构建参数列表、单次 `executemany` 批量（语义零回归：先 DELETE 旧 job 再整批 INSERT；`_append_scan_results` 保留 `INSERT OR REPLACE` 幂等覆盖）。新增 `tests/test_scan_bulk_insert.py`（3 项：批量行数正确、空列表不报错、续跑幂等覆盖）。全量 `pytest tests/` 升至 361 passed, 15 deselected。 | ✅ 0.10.27 |
| W61 | **_connect() 线程级连接复用（消除每操作开关连接抖动）**：实测 `analyze_one_stock` 单次内 `fetch_bars`/`get_industry`/`get_financial`/`get_stock_name`/`cache.get`/`cache.put` 共 11~13 次 `_connect()`（每次新建并关闭 sqlite 连接 + 设 WAL pragma），全市场数千票 = 数万次连接开闭。改为每线程持有一条连接（`threading.local`）：新增 `_ConnWrapper` 代理转发到真实连接，复用期内 `close()` 变 no-op（连接归线程/进程持有，退出由 OS 回收）；`_connect()` 复用前 若残留未提交事务则 `rollback`，保证事务语义不变。读路径无写锁、多连接经 WAL 并发安全，写入仍走既有 `_lock` + `commit`。实测：同线程整批 5 票真实 `sqlite3.connect` 调用 由 55~65 次降至 0 新增（首条在 `AnalysisService` 构造时开，后续全部复用）；线程池扫描即每线程 1 连接、进程池即每进程 1 连接。新增 `tests/test_connection_reuse.py`（4 项：同线程复用/线程隔离/未提交回滚/已提交保留），并更新 `tests/test_w41_review_fixes.py` 的 `test_data_fingerprint_closes_connection` → `test_data_fingerprint_reuses_connection` 以锁定新契约。全量 `pytest tests/` 升至 365 passed, 15 deselected。 | ✅ 0.10.27 |
| W62 | **_ensure_scan_data 三连查询合并为单条 SQL**：扫描前行情覆盖率检查原用 3 条独立查询（1 次 `MAX(date)` + 2 次 `COUNT(DISTINCT code)` 全表扫描），合并为单条 SQL（1 次 round-trip + 1 次全表扫描，通过子查询物化 `MAX(date)` 复用），语义零回归（空表时 `db_latest=''`、`cov_n=cov_all=0` 与原分支行为一致）。新增 `tests/test_scan_coverage_sql.py`（2 项：合并 SQL 与原三连查询等价、空表边界）。全量 `pytest tests/` 升至 367 passed, 15 deselected。 | ✅ 0.10.27 |
| W63 | **扫描上下文批量预取行业 + 财务**：`build_market_context` 逐票查 `get_primary_industry` + `get_financial`（全市场扫描 5000 票 = 数千次查询）改为在 `_scan_worker` 每批 codes 一次性批量预取（新增 `MetaRepoMixin.get_primary_industries` / `AnalysisRepoMixin.get_financials` 两个 IN 查询方法，各取每 code 最新一条；`SectorClient.get_industry` 新增 `primary` 参数跳过逐票查库；`build_market_context`/`analyze_one_stock` 新增 可选 `ctx_cache` 透传）。指数已有会话级缓存、行业 K 线已实例级缓存，不重复查。每批 N 只的 2N 次逐票查询降为 2 次 IN 查询。新增 `tests/test_batch_context.py`（2 项：批量方法正确性、`ctx_cache` 与逐票查库结果一致）。全量 `pytest tests/` 升至 369 passed, 15 deselected。 | ✅ 0.10.27 |
| W64 | **Web 启动回归修复（W53 拆分连带缺陷）**：用户重启报 `ImportError: attempted relative import with no known parent package`——`app.py` 由 `streamlit run ...app.py` 以**脚本方式**加载（`__package__` 为空），而 W53 把视图拆进 `views/` 后顶层用了 `from .views.* import *` 相对导入；且拆分后 5 处跨 view 函数调用断链（`scan.py`→`_add_watchlist_widget`、`sector.py`/`system.py`→`_render_scan_table`、`system.py`→`_render_excel_download`），扫描页/系统状态页渲染 `NameError`。修复：① `app.py` 5 行相对导入改为 `mystery.apps.web.views.*` 绝对导入（顶部已把项目根插入 `sys.path`，脚本方式与包方式均可加载）；② `scan.py`/`sector.py`/`system.py` 补 3 处显式跨 view import（依赖 `stock ← scan ← sector/system` 单向无环，公开 API 与 `import *` 符号汇聚不变）。AST 全量排查悬空调用归零（仅 `_run_sync` 嵌套闭包误报）。新增 `tests/test_web_app_import_mode.py`（3 项：顶层无相对导入、`__package__` 为空时脚本方式逐条 import 可解析、跨 view 符号已绑定）——现有 `test_web_pages_smoke.py` 是 integration 且用包方式 `import mystery.apps.web.app`，恰好测不出这两类缺陷。验证：AppTest 脚本方式冒烟 9/9 通过（修复前 2 项 `NameError` 失败），全量 `pytest tests/` 升至 372 passed, 15 deselected。 | ✅ 0.10.27 |
| W65 | **修复测试污染生产自选股（`data/watchlist.json` 被 pytest 清空重写）**：用户反馈 2026-11-05 日报「扫描 3 只」而非全部自选股。排查：`watchlist.json` 仅 3 条（000001/600036/600519）且全为 `tdx_local`，mtime 11-05 09:24 正是跑全量测试的时刻；而通达信 `zxg.blk` 实有 114 只。根因：`tests/test_tdx_boards.py::patch_tdx` 只 `monkeypatch` 了 `_DEFAULT_BOARDS_PATH`，**漏了 `_DEFAULT_WATCHLIST`**——fixture 内 `wl.save_watchlist([])` 直接清空生产自选股，随后 `sync_tdx_boards` 写入 mock 的 3 只；每次 `pytest tests/` 复现（`test_web_pages_smoke.py` 等不覆盖，故长期未察觉）。修复：① fixture 补 `monkeypatch.setattr(wl, "_DEFAULT_WATCHLIST", str(tmp_path/"watchlist.json"))`；② 新增 `tests/test_watchlist_isolation.py` 静态防回归（凡调用 watchlist 写 API 的测试文件必须含 `_DEFAULT_WATCHLIST` 隔离）；③ 用 `import_from_tdx` 从 `zxg.blk` 恢复 114 只并清理 3 条测试残留，恢复后与 zxg 严格相等（missing=0 / extra=0，不动 `tdx_boards.json` 板块快照）。验证：修复后全量测试前后 `watchlist.json` sha256 不变（`6246b78…`，114 条），全量 373 passed, 15 deselected。 | ✅ 0.10.27 |
| W66 | **Web 视图悬空全局名清零（W53 拆分残留，第二轮根治）**：用户重启报 `NameError: name '_render_scan_table' is not defined`（`components.py::_render_bg_tasks` 调用定义在 `scan.py` 的函数）。根因有二：W64 的 AST 排查只覆盖 stock/scan/sector/system 四个模块、漏了公共层 `components.py`；且只检查函数调用，漏了变量/模块级名引用。改用**字节码级**检查（反汇编全部 code object 的 `LOAD_GLOBAL`/`LOAD_NAME`，比对模块 `__dict__` + builtins）一次查出 3 处悬空：`components._render_bg_tasks → _render_scan_table`、`scan._enrich_scan_rows → logger`、`scan._render_excel_download → datetime`。修复：`components` 改函数内延迟导入（底层模块顶层 import `scan` 会循环）；`scan.py` 补 `logger = logging.getLogger(__name__)` 与 `from datetime import datetime`。新增 `tests/test_web_no_dangling_names.py` 8 项（6 模块字节码零悬空 + components 无顶层 views.scan 导入 + scan 模块级依赖存在），并用 AppTest 注入已完成后台任务真实渲染该分支验证（2 张表、无异常）。全量 381 passed, 15 deselected；integration 冒烟 9/9。 | ✅ 0.10.27 |
| W67 | **同一设备 48 小时免登录（Web 鉴权持久化）**：用户反馈刷新页面就要重新登录。根因：登录态只存 `st.session_state["_auth_ok"]`，刷新 = 全新 Streamlit session，必然清空。方案（零新依赖、纯标准库）：复用 W42 的 HMAC token（`exp.nonce.sig`，密钥派生自凭据 hash），登录成功后由 `components.html` 注入 JS 写持久 cookie `mystery_auth`（`max-age=172800`、`SameSite=Lax`、`path=/`）；刷新时 WS 初始请求带上 cookie，由只读 `st.context.cookies`（Streamlit 1.61 原生）读回验签放行。写 cookie 放在 `st.rerun()` 之后的首次 run（`_auth_need_cookie` 标志），避免 rerun 打断 JS 组件渲染。cookie 与 token 双重 48h 时效，改口令/换凭据即全量失效；`?at=` 跨标签 token 仍 24h 不变；env `MYSTERY_WEB_AUTH_REMEMBER_HOURS` 可调时长（0=关闭，退回每次登录）。新增 `tests/test_w67_remember_cookie.py` 10 项（TTL、JS 转义、cookie 验签、require_login 放行与回退、写端组件调用）。验证：Playwright 端到端写端实测 cookie 有效期 48.0h；读端真实生产页四步对照（无 cookie→登录页、带 cookie→业务页、再刷新→仍业务页、清 cookie→登录页）全部 PASS；全量 391 passed, 15 deselected, 0 failed。生产服务已重启加载新代码。 | ✅ 0.10.27 |
| W68 | **三浪主升策略扫描（多周期位置 / 九条铁律 / 十步流程 / 组合风险 / 仓位）**：用户要求「增加策略扫描，评估日线周线月线位置」「同时持有多个高度相关的标的时计算组合总风险」。新增 `mystery/core/wave3.py`（纯规则零 IO，不 import czsc / 不联网 / 不读写 DB）：① `assess_positions` 日/周/月**位置**评估（MA 排列趋势方向 + 近 60 根区间价格分位 + MA20/MA60 位置 + MA20 斜率 + 三周期共振），缺周期诚实标「数据不足」不凑数；② `detect_wave_structure` 可回测的分段极值识别（严格 i0 一浪起点 < i1 一浪高点 < i2 二浪低点 < i3 突破，含涨幅/回撤区间/收阳占比/缩量/放量/企稳/追高/止损/衰竭全套门闩）；③ `iron_rules` 九条铁律逐条判定（原文第 4/6 条带「最好」→ 默认 soft 偏好只影响 `rule_quality`，`--strict` 升级硬否决；第 9 条为元规则）；④ `workflow` 十步流程状态机（衰竭只在其已突破后触发第 10 步，回调期跌破 MA20 不跳止盈）；⑤ `position_size` 仓位 = 账户总资金×单笔风险比例÷(买入价−止损价)，含整手、无止损/除零/非正资金/单票市值上限保护；⑥ `correlation_matrix`/`portfolio_risk` 组合总风险 `R=sqrt(ΣᵢΣⱼ rᵢrⱼρᵢⱼ)`（ρ 越界 clamp、非半正定截断、缺样本按 0 并记 `assumed_pairs`、超风险预算给 `scale_down` 等比缩放）。新增 `mystery/services/wave3_scan.py` **只读**编排：默认纯本地日 K、周/月由本轮同一份日 K `resample_bars` 派生（qfq 锁定）、名称取证券表、不写 `scan_jobs`/`scan_results`/`analysis_cache`、不碰生产自选股；CLI `czsc-mi wave3`（`--symbols/--watchlist/--market/--limit/--equity/--risk-pct/--strict/--online/--json/--min-stage/--verbose/--max-position-pct/--max-total-risk-pct/--high-corr/--min-bars`），末尾固定输出免责声明。**不改 `AnalysisResult`、不产出综合评分、不复用 Mystery 计分规则**，与唯一计分入口并行，不构成 AGENTS §3.1 所禁的第二套计分，`RULE_VER` 不变。新增 `tests/test_wave3.py` 39 项（合成三浪序列 + 各铁律否决 + 仓位边界 + 相关性/组合风险 + 状态机 + 服务层只读 AST 守卫），写 API 名用字符串拼接规避 W65 静态扫描误判。实测 `czsc-mi wave3 --symbols sh600519 sz000001 sh600150 --equity 1000000 --risk-pct 0.01`：三只分别「回避/观察/回避」（策略严格，非每日必有信号），全量 `pytest` 升至 **430 passed, 15 deselected, 0 failed**。策略原文与免责声明见 `docs/W68_三浪主升策略扫描.md`。 | ✅ 0.10.28 |
| W69 | **三浪主升结论合并进扫描结果**：用户要求「合并到扫描结果中」，把 W68 的独立只读 CLI 结论接入既有扫描链路。① `mystery/services/wave3_scan.py` 新增 `attach_wave3_to_results(results, db, client)`：在 `scan_market` 收齐结果、**写库前**原地附加 `wave3`（精简单票结论：verdict/phase/多周期位置与共振/趋势允许/九铁律硬项通过数与失败项/十步流程/买点/止损/建议仓位/组合缩放，约 300B/票，避免完整 assessment 约 4KB 撑大 payload）与 `wave3_portfolio`（组合总风险/占权益/scale_down/高相关对数/免责声明，每行一份保证按信号过滤后仍可读）；复用 `evaluate_portfolio` 一次算完逐票评估 + 组合风险，注入本次扫描用的 `MarketDataClient`/`MysteryDB` 保证同源同库，日 K 纯本地只读、周/月由同一份日 K `resample_bars` 派生。② 接入点：`scan.py::_persist_or_return` 落库/返回前调用（覆盖进程池/线程池/串行/`no_persist` 全部路径）；`--resume` 三处收尾改走 `_resume_results`，附加后 `UPDATE scan_results SET payload_json` 回写保持库表一致。整体 try/except 硬隔离，任何异常只记 warning、绝不改动既有结果或中断落库。③ 展示层同口径复用 `wave3_summary_line`：CLI `scan` 逐票打印 `三浪=` + 末尾固定输出组合摘要与免责声明；Web 扫描表新增 10 列（旧 job 缺字段显示 `-`）并在表头下加组合摘要行；日报 Excel `SUMMARY_COLS` 加 10 列且 QA 行追加摘要，HTML 卡片加 8 项指标与「三浪候选」标签 + 头部摘要行。④ 开关 `MYSTERY_SCAN_WAVE3`（默认 1，置 0 回到旧行为）、`MYSTERY_SCAN_WAVE3_MAX`（0 不限，>0 只评估按分降序前 N 只，其余标「未评估」）、`MYSTERY_SCAN_WAVE3_STRICT`；资金/风险比例复用 W68 env。**不改综合评分、不改三类信号、不改 `AnalysisResult`、不改 `RULE_VER`、不改 `scan_results` 表结构**（零迁移），不写生产自选股。实测 `czsc-mi scan --watchlist --limit 3 --no-persist`：逐票「三浪=回避」+ 组合摘要与免责声明正常；Excel/HTML 列、摘要、免责与 Web 模块导入端到端全绿；全量 **448 passed, 15 deselected, 0 failed**。附带修复 W61 `test_thread_isolation` 偶发 flaky：原以 `threading.get_ident()` 作 dict key，线程结束后 ident 可被新线程复用，曾把 3 个结果覆盖成 1 个导致 `assert 1 == 3`；改用 list + Lock 收集，语义不变。 | ✅ 0.10.29 |
| W70 | **三振（true_resonance）实现合理性与准确性审计（纯只读，不改代码）**：用户要求「分析三振实现是否合理准确」。全链路核对 `build_market_context → three_resonance_analysis → calculate_resonance_score → scorer.combine → AnalysisResult.true_resonance → 日报/Web`，结论「框架合理但核心信号有效性从未被验证」。确认合理：core 零 IO 纯函数、无未来函数、unknown/异常一律保守降级、年线一票否决不被复活、行业腿数据源可靠（生产库板块 K 线 62 万行、覆盖率 90.5%）、DB 列与 payload 167/167 一致。发现问题：P1-1 生产历史 `true_resonance=1` **0 行**且正例测试零覆盖（结构性主因：大盘腿要求「向上」，当前 167/167 大盘低位/向下 → 理论最高 75<85）；P1-2 `is_true` 未检查「大盘非高位」却详情写死该承诺（高位+资金满分→85→True）；P1-3 `pipeline` 把 `three_resonance_analysis` **算两次**且 `basic_filter` 早退使 `signal` 共振字段硬编码 0，与 `bd.resonance` 分裂（实测 75/167 不一致）；P2-1 三级共振用宽松 OR 个股腿 + 归因写死；P2-2 大盘两套口径（`market_env` 更严但不进 scorer）；P3 行业腿两列各自 `dropna()` 会错位。**关键前置**：先核实生产库是 `/home/ai/ai_runner/stock/data/db/mystery_cache.db`（2.3GB，`.stockrc`/`daily_pipeline.sh` 显式 export），仓库内 170MB 默认库板块表全空，误用会得出「行业腿恒失效」的错误结论。审计脚本 `/tmp/w70_audit*.py` 纯只读。报告见 `/workspace/三振实现审计报告.md`。 | ✅ 审计（无提交） |
| W71 | **三振实现审计问题修复 + 正向验证补强（按 W70 建议 1/2/3/4/6 落地）**：用户要求「执行」。只收紧/纠偏、不放宽触发条件，**不改综合评分公式、不改三类信号、不改 `AnalysisResult`、不改 `RULE_VER`**。① P1-2：`calculate_resonance_score` 的 `is_true` 增「大盘非高位」硬门闩（此前仅 -15 软惩罚，资金满分时高位仍判 True 与文案矛盾），新增 `gates`/`reject_reasons` 显式记录每道门闩；② P1-3：`pipeline.run_mystery` 只算**一次** `three_resonance_analysis`，同一份结果同时供 `bd.signal`（经新增可选 `resonance` 参数复用）与 `bd.resonance`；`comprehensive_signal_analysis` 年线早退路径改填真实共振字段（不再硬编码 0/无共振），但 `综合评分` 仍恒 0、`真三振` 恒 False（一票否决不被复活，双保险），消除日报(`resonance`)与 Web/CLI(`signal`)同票两个数字；③ P2-1：三级共振个股腿改用与真三振一致的严格腿（评分 `个股共振==30`），并按 `reject_reasons` 动态归因，删除写死「资金/位置条件不足」；④ P3：`calculate_industry_score_from_sector` 收盘价/成交额按同一行对齐后再 dropna（无 NaN 时行为不变）；⑤ P1-1 补 `tests/test_w71_resonance.py` 27 项（正例 100 分/85 边界/高位否决/资金 8-0/缺数据降级/集成链路真触发且有区分度），并做**生产库真实指数历史回放**（`sh.000001` 756 根 2023-09→2026-11）：128 个滚动窗口中 19 个「大盘向上+非高位」全部触发真三振、其余 0 触发，证明信号非死路径；42 个「大盘向上+高位」窗口旧口径会误报 True、新口径全部拦下，量化 P1-2 价值；最新窗口大盘向下+低位(pos 1%)解释了近期 0 触发是市场环境而非 bug。生产库 5 只真实票实证 `signal`/`resonance` 共振评分 100% 一致（含 4 只年线否决票）、综合评分不变。全量 **475 passed, 15 deselected, 0 failed**；integration **9 passed, 6 skipped**；只读 CLI 扫描端到端正常。**未执行**（按 W70 标注「改信号语义需先定口径 + 金标对拍」）：建议 5 接入 `market_env` 严格大盘腿 / 处理指数 1-3 天滞后、建议 7 重评 85 阈值 / 暴露三级共振为可过滤信号——保留待用户拍板。 | ✅ 0.10.30 |
| W72 | **三振共振口径参数化（按 W70 建议 5/7 落地，默认零变化 + 显式开关）**：用户「确认修改」，承接 W71 保留待拍板项。坚持「不改默认语义、不升 `RULE_VER`、不动综合评分/三类信号/AnalysisResult」：① `core/resonance.py` 新增 `DEFAULT_RESONANCE_OPTIONS` + `resolve_resonance_options`（非法值保守回退）、`analyze_market_trend_yearline`（站年线 MA250 + MA5>MA20>MA60>MA250 多头顺次排列，`position` 仍用近 120 日分位使 W71「大盘非高位」门闩口径不变、<250 根判 unknown 绝不放行）、`index_lag_days`（个股最新日−指数最新日，缺日期诚实 unknown）；② `calculate_resonance_score` 把硬编码 85 门闩参数化（默认 85.0，门闩标签仍渲染「共振评分≥85」保持 W71 测试兼容）、`analyze_capital_flow` 把「资金≥8 / 量比≥1.5」参数化（默认不变）；③ `three_resonance_analysis`/`comprehensive_signal_analysis`/`run_mystery` 增加 `options` 透传，结果附纯增量诊断字段 `共振口径/指数滞后天数/大盘腿降级`；④ **core 零 IO**：`analyze.py::resonance_options_from_env()` 从 5 个 `MYSTERY_RESONANCE_*` env 搬运到 core；⑤ **缓存键修复**：`resonance_cache_tag()` 把口径纳入 `analysis_cache` 键（W23「改任何一项必 miss」契约），默认返回 `''` 使既有缓存 100% 命中零失效，开启口径后独立键空间避免不同口径结果互相污染；⑥ 建议 7 三级共振只读暴露为 `--signal three_resonance` 可过滤信号（从 `mystery.resonance.三级共振` 读，缺字段/unknown 当 False），**不改 `classify` 返回契约**（保护 `test_no_signals_default` 精确断言）。**历史金标对拍**（生产库 `sh.000001` 756 根 100 个滚动窗口）：ma 口径判向上 52 窗口/真三振触发 17，yearline 严格口径向上 43/触发 9（更保守，切换会改语义故不设默认）；阈值 80/85/90 在 score 80~100 网格上触发 21/16/11，且降阈值不绕过高位等硬门闩（gates 为 all）；生产实测指数最新日 2026-11-03、主流个股 2026-11-06、lag=3 属常态 → 默认 `index_max_lag_days=None` 只诊断不降级（零误伤），设 3 时仅 lag>3 收紧。真实数据 env 注入实证：默认 tag='' / ma/85/8、开启后 tag 非空 / yearline/80/9，`use_cache=False` 与缓存键隔离均 PASS。全量 **501 passed, 15 deselected, 0 failed**（连跑两轮稳定）；integration **9 passed, 6 skipped**；CLI 新信号入口与默认只读扫描均正常。**严格大盘腿/降阈值经 W73 已设为生产默认**（yearline / 80），切换前已用生产库 `sh.000001` 756 根 100 窗口回放验证：旧 ma/85 触发 17 → 新 yearline/80 触发 9（更严格），且六道门闩 all() 不回退、34 个历史高位窗口被否决、可一键 env 回退到 ma/85 基线（== core 库级基线），见 §12.11 与 `docs/W73_三振生产默认_严格大盘腿_降阈值.md`。 | ✅ 0.10.31 |
| W73 | **三振生产默认改为严格大盘腿 + 降阈值（按 W70 建议 5/7 收口）**：用户「修改 严格大盘腿 / 降阈值」。在 W72 参数化开关之上，把**生产默认**从 `ma/85` 切换为 `yearline/80`（阈值档位取 W72 唯一做过生产库金标对拍的 80）。设计原则不变：**不改综合评分公式、不改三类信号、不改 `AnalysisResult`、不升 `RULE_VER`、core 零 IO**。分层落地：① **core 库级基线保留 `ma/85`**（保护 W71/W72 共 53 项金标测试，其合成指数仅 160 根 < yearline 要求的 ≥250 根，若直接改 core 默认会破坏正向验证）；② **service 层生产默认切到 `yearline/80`**——`mystery/services/analyze.py::PRODUCTION_DEFAULT_RESONANCE_OPTIONS = {"market_mode":"yearline","true_threshold":80.0,...}`，`resonance_options_from_env()` 未命中任何 env 时回退到它而非空 dict，使生产默认生效且 Web/CLI/scan 全链路统一；③ **缓存隔离**：因默认不再是 `ma/85`，`resonance_cache_tag()` 在「无 env 覆盖」时也基于 `PRODUCTION_DEFAULT_RESONANCE_OPTIONS` 归一化出**非空稳定 tag**，旧 `ma/85` 缓存不会被新口径命中（W72 原「默认空 tag」契约随之收紧，属预期内语义收紧）；④ W72 两个旧契约测试（`test_run_rules_passes_env_options_to_pipeline` 断言注入稀疏 dict、`test_resonance_cache_tag_default_is_empty` 断言默认 tag 空）随契约更新为新语义断言，并新增 `tests/test_w73_production_default.py` 覆盖：生产默认生效 / env 优先 / 缓存 tag 非空且稳定 / 一键回退==core 基线 / 门闩 all() 不回退。回放实证（生产库 `sh.000001` 756 根 100 窗口）：旧 ma/85 大盘向上 52→真三振 17；新 yearline/80 大盘向上 43→真三振 9；六门闩回归 PASS；34 个历史高位窗口被新默认否决（降阈值未放行误报）；指数 lag=3 天默认只诊断不降级。全量 **517 passed, 15 deselected, 0 failed**；integration **9 passed, 6 skipped**。 | ✅ 0.10.32 |
| W74 | **三振共振口径网页配置（运行时覆盖层 + 一键还原默认值）**：用户「这些参数可以在网页中修改，可以一键还原默认值」。在 W73 之上引入运行时覆盖层文件（默认 `data/resonance_override.json`，env `MYSTERY_RESONANCE_OVERRIDE` 可重定向），`services/analyze.py` 新增 `RESONANCE_OVERRIDE_PATH` / `RESONANCE_FIELDS`（表单字段单一来源）/ `load_resonance_override` / `save_resonance_override`（原子写 `.tmp`→replace，只存已知字段）/ `clear_resonance_override`（一键还原=删文件）/ `resonance_override_exists` / `resonance_options_default`；`resonance_options_effective()` 改为合并「生产默认 → 覆盖层文件 → 显式 env（最高优先）」，core 零 IO 不变、非法值仍由 `core.resolve_resonance_options` 兜底。`mystery/apps/web/views/system.py::render_resonance_config` 在「系统状态」页顶部渲染：当前生效 vs 生产默认对比表、表单（大盘腿/阈值/资金门槛/指数滞后降级）、「保存配置（立即热生效）」、`🔄 一键还原默认值`、风险提示。保存即写文件、下次请求热生效无需重启；`resonance_cache_tag()` 基于生效口径生成，改口径即换键使旧缓存自动失效重建（W23 契约）。新增 `tests/test_w74_resonance_override.py` 7 项（覆盖层无/有、save→load 往返、effective 合并、clear 还原、env 优先于覆盖层、缓存键随口径变化、损坏文件安全回退），覆盖层经 fixture 重定向临时目录零生产污染。全量 **524 passed, 15 deselected, 0 failed**；integration **9 passed, 6 skipped**；网页表单与 CLI/scan 共用同一覆盖层文件，口径绝对一致。 | ✅ 0.10.33 |
| W75 | **修复「后台扫描任务一直卡在最后」（超大池三浪收尾卡顿）**：用户报障。只读诊断证据链：心跳 `scan done=5580/total=5580` 停在 12:40、`scanlock` 曾被持锁的 Web 进程持有、本次全市场扫描未写库（最新 job 仍 11-06）、进程 2.2GB RSS 且服务中途重启（`NRestarts=2`）。根因是 W69 三浪附加 `attach_wave3_to_results` 在逐票 `done=total` **之后**收尾执行且**完全不报进度**：`MYSTERY_SCAN_WAVE3_MAX` 默认 0 不限 → 对 5580 只逐只查库+resample+三浪评估，候选间再算 **O(C²) 纯 Python 相关性矩阵**（实测 600 候选 18s、外推全量约 25 分钟），叠加 Web 后台任务字典 `status=running` 永不翻 done → 页面停在 100% 无限转圈。修复（service 层、core 零改动、不改评分/信号/`RULE_VER`/三浪字段结构）：① **超大池自动限流**：仅当 `MYSTERY_SCAN_WAVE3_MAX` 未显式设置且 `len(results)>MYSTERY_SCAN_WAVE3_AUTO_TRIGGER`(默认500) 时自动只评估按分降序前 `MYSTERY_SCAN_WAVE3_AUTO_MAX`(默认200) 只、其余标未评估；小池(自选股168)零变化；显式 `MAX=0` 强制全量可完整回退 W69；summary 加 `auto_limited/cap_reason/cap/pool_size`，`wave3_summary_line` 追加限流提示使日报/Web/CLI 可观测；② **收尾进度可见**：`attach_wave3_to_results` 加可选 `progress_cb` 逐票报 `(k,n,"收尾·三浪主升评估")`，`scan.py` 的 `_attach_wave3/_persist_or_return/_scan_market_impl` 透传、写库前报「收尾·写入扫描结果」，`_cb` 收尾阶段心跳保持满进度+阶段 label(不回退 0/N)；③ **僵尸任务防护**：`components.py::_bg_launch` cb 支持第3参数 stage + 记录 updated，`_bg_running_fragment` 区分逐票/收尾/疑似失联三态，超 `_BG_STALE_SECONDS`(600s) 无更新显示清除按钮不再无限转圈。生产库只读实测：600 只 results 收尾 **4.45s**（限流评 200、400 未评估）、显式 `MAX=0` 全量 200 只 4.22s 与旧行为一致（对比修复前全市场约 25 分钟+2.2GB）。新增 `tests/test_w75_scan_tail.py` 16 项；全量 **540 passed, 15 deselected, 0 failed**；integration 9 passed/6 skipped；部署清理 `.tasks.json` 陈旧心跳残留。 | ✅ 0.10.34 |
| W76 | **三浪评估上限网页配置 + 结果列「名称在前」**：用户两点要求。① 新增 `mystery/services/runtime_settings.py` 共享运行时覆盖层基础设施：统一目录 `<repo>/data`（包位置绝对路径，不受 cwd/`MYSTERY_DB_PATH` 影响）、`resolve_override_path`/`load/save/clear_override`（原子写、损坏回退）；**顺带修复 W74 缺陷**——原 `Path(os.environ.get(...) or "") or 默认` 中 `Path("")` 恒为 `Path(".")` 且布尔为真，生产共振覆盖层退化成当前目录，导致 `override_exists()` 恒 True、读取报 `IsADirectoryError`、网页保存/还原失效；现 `analyze.RESONANCE_OVERRIDE_PATH` 正确落到 `czsc_mi/data/resonance_override.json`。② 三浪 5 个参数（`MYSTERY_SCAN_WAVE3` / `MAX` / `AUTO_TRIGGER` / `AUTO_MAX` / `STRICT`）改为统一经 `scan_wave3_options_effective()` 读取：**稀疏合并 覆盖层文件 → 显式 env（最高优先）→ 代码默认**，未设置项不出现，保持 W75「MAX 未显式设置才自动限流」语义；`wave3_scan.attach_wave3_to_results` 的 env 读取全部改走该入口，Web/CLI/日报/扫描收尾同口径、下次扫描热生效。③ Web「系统状态」页新增 `render_scan_wave3_config()`：生效 vs 生产默认对比表、表单（策略开关/触发阈值/**评估上限**/严格模式）、高级「评估上限模式」（自动限流 / 固定上限 / 强制全量，后者带 W75 卡顿警告）、「保存（下次扫描热生效）」与「🔄 一键还原默认值」；强制全量写 `MAX=0`、固定上限写 `MAX=N`、自动限流**不写 MAX 键**。④ 结果列统一「名称在前、代码在后」：Web 扫描表、真三振池、Excel 汇总 `SUMMARY_COLS`、wave3 CLI 表头与数据行；HTML 日报原本即名称在前。同步把 `tests/test_excel_summary.py`、`tests/test_board_column.py` 里硬编码 `row[0]`（首列=代码）改为按表头名定位，并给 W69/W75 测试加覆盖层隔离（避免网页保存过配置污染单测基线）。core 零改动，不改评分/信号/`RULE_VER`/列集合。新增 `tests/test_w76_scan_wave3_override.py` 15 项；全量 **555 passed, 15 deselected, 0 failed**；端到端实证：默认 effective 空/mode=auto，网页保存 `AUTO_MAX=50` 后 600 只池实际限流 cap=50、550 只未评估，一键还原回默认；生产无覆盖层残留。 | ✅ 0.10.35 |

P4 漂移验证（2026-08-28，20 只样本，同一份数据）：Top5 排序不变，
仅 up 笔股票分上移（sz000001 49→52.7，sz000651 22.8→34.0），否决股保持 0。

性能修复（2026-08-29）：`indicators.py` 9 个热点函数原用 `.iloc[i]['col']`/`.loc[i, col]`
逐行访问，pandas 3.0 Arrow 后端下单票 enrich 达 90s+。已全部改为 numpy 数组向量化
（递推类 OBV 用 numpy 循环），新旧实现对照 57 列全等（含旧版 down 条件用 i-1 MA20
的不对称逐字复刻）。坑：pandas Series 与 numpy 混算会按 index 并集对齐（up 变 2669 行），
必须统一转 numpy 数组。web 端 `_stock_pick_options`（全市场名称列表）加
`st.cache_data(ttl=600)`，避免每次 rerun 无缓存拉全市场列表。

## 10. 运行环境

```bash
source /home/ai/ai_runner/venv/bin/activate   # 原机示例；任意 venv 均可
export MYSTERY_DB_PATH=/home/ai/ai_runner/stock/data/db/mystery_cache.db
export MYSTERY_CHAN_ENABLED=1        # 1=缠论结构展示（默认开）
export MYSTERY_CHAN_SCORE=0          # 1=缠论混合分（默认关，综合分=Mystery 1.22.30）
export HITHINK_FINANCE_API_KEY=...   # 环境已有；不入库
export THS_FUYAO_SCRIPT=/home/ai/ai_runner/stock/Financial-API/python/toolkit/fuyao/scripts/fuyao.py
export THS_MARKETDB_DIR=/home/ai/ai_runner/stock/Financial-API/data
cd /home/ai/ai_runner/stock/czsc_mi
czsc-mi analyze --stock sh600519
```

本机路径约定全部收敛在 `scripts/start_web.sh` 与 `scripts/daily_pipeline.sh`
（脚本内允许默认值）；`mystery/` 与 `config/` 业务文件零绝对路径（验收：`rg -n "/home/ai/ai_runner" mystery config` 为空）。

## 11. 已知缺口

- 金标集成测依赖原机实盘数据（THS/TDX/生产 DB），已拆双层：离线 fixture 锁分（test_score_offline），
  集成测打标 @integration 默认跳过。W48 起集成金标加「行情日≠金标快照日→skip」守卫
  （gold fixture 的 date 字段为锚），跨年线滤网漂移不再产生假失败；同日对拍仍用 stash 基线法。
- 迁移框架已落地（W21）：`_init_db` 按文件名序执行 `mystery/store/migrations/001–003`，
  记账表 `schema_migrations`，语句级执行、容忍重复列。改列/加表一律走迁移文件。
- 缠论混合分（0.10.0/6C 起）已用 30 只快照标定规则表替换旧浅规则（±10/±5/±8），
  含 czsc 买卖点/背驰标签（仅 `MYSTERY_CHAN_SCORE=1` 路径进分，「其他」标签计 0）；
  生产默认关，综合分仍 Mystery 1.22.30。打开后 `rule_ver=mystery-0.10.0-chan`，
  勿与 1.22.30 金标比绝对值。权重 0.55/0.25/0.20 冻结。
- 无 CI 之外的发布管道（无 wheel 构建/发布配置）。
- scan 三类信号中 `chip_low` 依赖近20日均换手：turn 来源 = 官方/legacy 原值优先，
  空值由本地股本快照派生（`sync-turnover`，W22/W26b）；无有效分母保持
  `chip_low_unknown`（不伪造）。覆盖率 QA 见日报「换手20日覆盖率/低位未知只数」，
  W27a 起按【自选】/【全市场】双口径分列（自选口径才是 18:00 验收指标）。
- 除权事件筛子（W26c `--from-adjustments`）事件类型以映射表为准：本地 MarketDB
  `raw_adjustment_events` 实测仅有 dividend_per_share/per_share_bonus/
  allotment_ratio/allotment_price 列（2026-09 探测，57232 行），**无回购注销/
  解禁/事件类型列** → 现只认送转+增发两类；此类股本变化依赖周日全市场
  `sync-shares`（W27d）兜底。上游若加列再扩 WHERE，不猜列名硬筛。
- tdx_api（tdx-api 容器）已实现并挂进 fallback，但容器未运行时会快速失败降级，
  不影响主链（db → ths_official 正常时不会触达）。

    - `mystery_analysis_cache` 孤儿死表已清理（W59）：schema.sql 历史定义删除，新增迁移 `migrations/004_drop_orphan_analysis_cache.sql`（DROP TABLE IF EXISTS，幂等）。调查确认无任何业务代码引用（真实分析结果缓存为 `analysis_cache`，由 002 迁移创建）。

## 12. 三浪主升策略扫描（W68）

策略原文完整收录于 [`docs/W68_三浪主升策略扫描.md`](docs/W68_三浪主升策略扫描.md)，
本节记录可执行口径与分层边界。

### 12.1 定位与边界

- 这是**独立的交易过滤与风控计算**：`mystery/core/wave3.py` 纯规则零 IO，
  `mystery/services/wave3_scan.py` 只读编排，CLI `czsc-mi wave3` 展示。
- **不改 `AnalysisResult`、不产出综合评分、不复用 Mystery 1.22.30 计分规则**，
  与唯一计分入口 `analyze_one_stock()` 并行，不属于 AGENTS §3.1 所禁的
  「第二套计分」；`RULE_VER` 不变、金标不变。
- 不写 `scan_jobs` / `scan_results` / `analysis_cache`、不参与 W25 扫描互斥锁、
  不碰生产 `data/watchlist.json`；默认纯本地日 K（零网络零写库），
  `--online` 才走统一多源出口。
- 周线/月线由**本轮同一份日 K** `MarketDataClient.resample_bars` 派生，
  锁定 `adjust="qfq"`，遵守 §2.3「一轮分析只锁一种复权、不为规则另读日 K」。

### 12.2 九条铁律（原文 → 可执行口径）

| 序 | 原文 | 实现判据 | 默认级别 |
|----|------|----------|----------|
| 1 | 只做上升趋势，不做下降趋势。 | 已判定周期无空头且日线或周线多头（`assess_positions.趋势允许`） | 硬 |
| 2 | 只做有明确第一浪结构的标的。 | 涨幅 ≥15%、段长 ≥5 根、段内收阳占比 ≥0.5 | 硬 |
| 3 | 第二浪必须出现合理的调整结构。 | 回撤 ∈ [0.30, 0.80]、不破一浪起点、调整 ≥5 根 | 硬 |
| 4 | 第二浪调整过程中最好缩量。 | 二浪/一浪均量比 ≤0.85 | **软**（`--strict` 升硬） |
| 5 | 第三浪必须有明确的向上突破信号。 | 收盘站上第一浪高点 | 硬 |
| 6 | 突破最好伴随成交量放大。 | 突破近 3 根最大量 / 二浪均量 ≥1.5 | **软**（`--strict` 升硬） |
| 7 | 没有明确止损位置，坚决不买。 | 止损 = 二浪低点 ×0.98，且买入价 > 止损、仓位公式有效 | 硬 |
| 8 | 错过最佳买点，不盲目追高。 | 相对一浪高点涨幅 ≤5%、突破后 ≤5 根 | 硬 |
| 9 | 只做符合交易系统的机会，不为了交易而交易。 | 前八条硬项全过且确有突破信号（元规则） | 硬 |

第 4/6 条原文用「最好」，故默认只影响 `rule_quality`（0~100 的规则质量，
**不是综合评分**），不否决；`--strict` 可升级为硬否决。

### 12.3 最终交易流程（十步状态机）

| 步 | 名称 | 判定标志 |
|----|------|----------|
| 1 | 市场环境筛选 | 多周期趋势允许 |
| 2 | 寻找底部反转标的 | 一浪结构成立且月线非空头 |
| 3 | 确认第一浪上涨 | `wave1.ok` |
| 4 | 等待第二浪回调 | `wave2.exists` |
| 5 | 观察缩量企稳 | 缩量 + 回调后不创新低 |
| 6 | 等待突破确认 | `wave3.breakout` |
| 7 | 分批买入第三浪 | 突破 + 铁律全过 |
| 8 | 设置保护性止损 | `stop_valid` |
| 9 | 跟随趋势持有 | 已突破且未衰竭 |
| 10 | 根据趋势衰竭信号分批止盈 | 已突破且跌破 MA20 / 跌破止损 |

> 衰竭信号**只在其已突破（第 7 步后）才触发第 10 步**；二浪回调期跌破 MA20
> 属正常调整，不得直接跳到止盈。状态机输出当前步、每步状态与下一步动作。

> 第一浪看趋势，第二浪等机会，第三浪赚利润。不需要每天交易，也不需要抓住所有行情。
> 真正值得等待的，是经过第一浪确认、第二浪充分调整、第三浪放量启动之后的高质量趋势机会。

### 12.4 日线 / 周线 / 月线 位置评估

每周期输出：趋势（多头/空头/震荡，MA5>MA10>MA20 且收盘>MA20）、方向 ±1/0、
MA20 斜率%、近 60 根区间价格分位（高位 ≥0.8 / 中位 / 低位 <0.3）、
相对 MA20/MA60 位置、根数。汇总给三周期共振与「趋势允许」。
**缺周期或根数不足一律标「数据不足」，不把未知当成顺势放行**（铁律一保守）。

### 12.5 仓位计算公式

> **仓位数量 ＝ 账户总资金 × 单笔风险比例 ÷（买入价格 － 止损价格）**

`position_size()` 按 A 股一手 100 股向下取整；无明确止损（`买入价 ≤ 止损价`）、
除零、非正资金、风险比例越界、单票市值超上限一律返回 0 股并给出原因。
取整后实际风险额 ≤ 风险预算，输出股数/手数/风险额/市值占比/止损幅度。

### 12.6 组合总风险（高度相关标的）

同时持有多个高度相关的标的时，各笔风险**不能简单相加**：

```
R = sqrt( Σᵢ Σⱼ rᵢ · rⱼ · ρᵢⱼ )      ρᵢᵢ = 1, ρ ∈ [-1, 1]
```

- `rᵢ` = 第 i 笔「仓位数量 × (买入价 − 止损价)」，即该笔风险敞口；
- 完全不相关（ρ=0）→ `R = sqrt(Σr²)`；完全正相关（ρ=1）→ `R = Σr`；
- 相关系数由各标的日收益序列 Pearson 计算，重叠样本 <20 或零方差的对按 0
  处理并记入 `assumed_pairs`（**未知不等于不相关**，诚实标注）；
- ρ 越界 clamp；矩阵非半正定（负相关过强）时合成值截断为 0 并标注；
- 输出分散比 `R/Σr`、高度相关对（|ρ| ≥0.70）、组合总风险占权益比；
  超过 `max_total_risk_pct`（默认 6%）时给 `scale_down` 系数，
  `evaluate_portfolio` 据此等比下调各候选的建议仓位（整手重算）。

### 12.7 主要参数（`mystery/core/wave3.py::DEFAULTS`）

| 参数 | 默认 | 含义 |
|------|------|------|
| `LOOKBACK` / `MIN_BARS` | 120 / 60 | 结构识别回看根数 / 单票最少日 K |
| `W1_MIN_GAIN` / `W1_MIN_BARS` / `W1_UP_RATIO` | 0.15 / 5 / 0.50 | 第一浪涨幅、段长、收阳占比 |
| `W2_RETRACE_MIN/MAX` / `W2_MIN_BARS` | 0.30/0.80 / 5 | 第二浪回撤区间与最少根数 |
| `W2_VOL_SHRINK` / `W3_VOL_EXPAND` | 0.85 / 1.50 | 缩量 / 放量门闩 |
| `CHASE_MAX` / `CHASE_MAX_BARS` | 0.05 / 5 | 追高幅度与突破后根数上限 |
| `STOP_BUFFER` / `LOT_SIZE` | 0.02 / 100 | 止损缓冲 / 整手股数 |
| `HIGH_CORR` / `MAX_PORTFOLIO_RISK_PCT` | 0.70 / 0.06 | 高相关阈值 / 组合风险预算 |

调整任一参数即等于调整策略口径，须同步本文档与回测结果。

### 12.8 免责声明

> 注意：艾略特波浪划分具有主观性，以上条件是交易过滤规则，不代表第三浪必然出现。
> 实际应用必须经过历史回测和模拟交易验证。

CLI 每次运行末尾固定打印该声明，`--json` 输出亦含 `disclaimer` 字段。

### 12.9 使用

```bash
czsc-mi wave3 --watchlist                       # 扫自选股，纯本地只读
czsc-mi wave3 --symbols sh600519 sz000001 --equity 1000000 --risk-pct 0.01
czsc-mi wave3 --market --limit 200 --strict --verbose
czsc-mi wave3 --watchlist --json > wave3.json  # 完整结果（含免责声明）
export MYSTERY_WAVE3_EQUITY=1000000 MYSTERY_WAVE3_RISK_PCT=0.01
```

### 12.10 合并到扫描结果（W69）

W68 的 `czsc-mi wave3` 是独立只读 CLI；**W69 起同一套规则已合并进
`czsc-mi scan` 的扫描结果**，一次扫描即可在日报 / Web / CLI 同时看到
三浪结论与组合总风险，不必再单独跑一次策略扫描。

**数据层**：`scan.py::_persist_or_return` 在写库前调用
`wave3_scan.attach_wave3_to_results`，给每条结果原地附加两个字段：

| 字段 | 内容 |
|------|------|
| `wave3` | 单票精简结论：`verdict`（候选/观察/回避）、`phase`、`position`（日/周/月位置摘要）、`resonance`、`trend_ok`、`zone`（三周期位置）、`stage`/`stage_name`、`hard`（硬项通过/总数）、`quality`、`failed_hard`、`entry`/`stop`、`lots`/`shares`/`risk_amount`、`scale_down`、`reason` |
| `wave3_portfolio` | 组合摘要：`scanned`/`candidates`、`equity`/`risk_pct`、`sum_risk`/`portfolio_risk`/`total_risk_pct`、`scale_down`、`high_corr_pairs`/`assumed_pairs`、`matrix_psd`、`note`、`disclaimer` |

字段随 `payload_json` 一起落 `scan_results`，`scan_results_of` / 日报 / Web
无需改动即可读到，**表结构零变更**（无迁移）。组合摘要挂在每一行，
`--signal` 过滤后任取一行仍可读到。`--resume` 断点续跑收尾时同样附加并
回写 `payload_json`，保证库表与内存结果一致。

**边界**：只读评估（不改综合评分 / 三类信号 / `AnalysisResult` /
`RULE_VER`、不写生产自选股），整体异常硬隔离（失败仅记 warning，既有扫描
结果原样保留）。注入本次扫描的 `MarketDataClient` / `MysteryDB`，与计分
同源同库同复权口径；日 K 纯本地只读、周/月由同一份日 K 重采样派生。

**展示**（组合摘要统一由 `wave3_summary_line` 生成，四处口径一致）：

- CLI：逐票 `三浪=<结论>`，末尾固定输出
  `[三浪主升] 候选 a/b · 组合总风险 … · 占权益 … · 仓位缩放 ×… · <免责声明>`。
- Web 扫描结果表：新增「三浪结论 / 三浪阶段 / 多周期位置 / 周期共振 /
  三浪铁律 / 三浪流程 / 三浪买点 / 三浪止损 / 三浪建议(手) / 组合缩放」
  10 列，表格上方一行组合摘要；旧 job 缺字段显示 `-`。
- 日报 Excel：汇总页加同 10 列，表格下方 QA 行追加组合摘要与免责声明。
- 日报 HTML：卡片加 8 项三浪指标 +「三浪候选」标签，头部一行组合摘要。

**开关**（env，不改默认即可用）：

| 变量 | 默认 | 说明 |
|------|------|------|
| `MYSTERY_SCAN_WAVE3` | `1` | 置 `0` 关闭合并，回到 W68 之前的扫描结果 |
| `MYSTERY_SCAN_WAVE3_MAX` | `0` | 0=不限；>0 只评估按分降序前 N 只，其余标「未评估」 |
| `MYSTERY_SCAN_WAVE3_STRICT` | `0` | 置 `1` 把第 4/6 条铁律升为硬否决 |
| `MYSTERY_WAVE3_EQUITY` / `MYSTERY_WAVE3_RISK_PCT` | 1,000,000 / 0.01 | 复用 W68 口径 |

超大股票池时三浪评估约 22ms/票（实测 168 只 3.8s），可用
`MYSTERY_SCAN_WAVE3_MAX` 设上限。策略严格，多数交易日候选为 0、
组合总风险为 0 属正常结果，不代表扫描失败；结论仍是交易过滤规则，
必须经历史回测和模拟交易验证（免责声明随每次扫描输出）。

### 12.11 三振共振：判断算法与口径开关

#### 12.11.1 三振（真三振）判断算法 —— Rust 生产实现（W241/W243 口径）

**概念**：三振 = 三级共振，即「大盘 + 板块（行业）+ 个股」同向。原版 Python 定义见
`docs/mistery20260524.md`；Rust 权威实现在 `mystery-core/src/scoring.rs::calculate_resonance_score`
（254–294 行），纯函数、零 IO。

**两层澄清（易混淆）**：

| 层 | 内容 | 状态 |
|---|---|---|
| 计算层 | 三振的「行业/板块腿」——`industry_up`，来自 `sector_kline` 板块指数K线 | **一直都有**，不依赖任何前端页面 |
| 展示层 | 「板块分析页」（W231 扫描详情 / W247 个股明细的板块研判区块） | 曾缺失、已补；页面缺失只影响展示，不影响三振判定 |

**第一步 · 四维评分（满分 100）**：

| 维度 | 分值 | 判据（Rust 实现） |
|---|---|---|
| 个股严格腿 | +30 | `basic_passed`（年线滤网）AND `stock_ok`（均线多头 或 收盘 > MA20） |
| 大盘向上 | +25 | `market.trend == "向上"`；生产口径 `volume_break` 放量突破（W100，收盘涨 + 量 ≥ 前5均量×1.2 + 量 > 前5均量），见 `scoring.rs::analyze_market_trend_volume_break` |
| 行业向上 | +25 | `industry_up == Some(true)`，来自板块强度分 > 12.5（见下） |
| 资金活跃 | ≤20 | `analyze_capital_flow`：量比 ≥ 1.5 / 换手 / 振幅分档，封顶 20 |
| 大盘高位 | −15 | `high_position_gate != "off"` 时扣分；生产默认 `off` → **不扣** |

**第二步 · 六门闩（全 true 才是真三振，`scoring.rs:274–282`）**：

| # | 门闩 | 判据 |
|---|---|---|
| 1 | `score_ok` | 共振评分 ≥ 阈值（生产默认 **80**） |
| 2 | `capital_active` | 资金活跃 |
| 3 | `market_up` | 大盘趋势向上 |
| 4 | `industry_up` | 行业趋势向上 |
| 5 | `stock_strict` | 个股严格腿 |
| 6 | `market_not_high` | 大盘位置非高位；`hard` 时参与否决，`soft`/`off` 时恒 true |

- 六门全 true → `level = "真三振（三级）"`、`is_true = true`；
  否则按评分降级：≥70 二级共振、≥45 一级共振、其余无共振。
- `third_resonance`（三级共振）单独输出 = `strict_stock && industry_up && market_up`，
  不含资金/高位门闩，可作可过滤信号。
- 展示层同一套门闩在 `mystery-server/src/resonance.rs::row_gates` **只读推导**，
  不重算评分、不改判（`None` = 数据缺失，绝不把 unknown 当 false 凑数）。

**板块腿（行业腿）数据来源链**：

```
sector_kline 表（生产库约 62 万行，个股覆盖率 90.5%）
  → stock_sector_rel 关联个股所属行业
  → mystery-core/src/sector_strength.rs::industry_score（9–32 行）
       强度分 = bias(MA20)[0~10] + 近10日涨幅[0~7.5] + 量能比(近5/近20均额)[0~7.5]   （0~25）
       > 12.5 判"行业向上" → industry_up = true
  → AnalyzeInput.industry_up 喂入 calculate_resonance_score（scoring.rs:397）
```

**生产默认口径**（`native_analyze.rs::production_score_options`）：大盘腿 `volume_break` /
真三振阈值 `80` / 高位风控 `off`。core 库级基线 `evaluate()` 仍保留 `ma/85/hard`
（保护 W71/W72/W197 金标测试），生产入口才切 W100/W241 口径。

**已知事实**：审计报告（`三振实现审计报告.md`）显示历史全库 `true_resonance=1` 为 0 条。
根因是**大盘腿**长期低位/向下（约束 +25 分与门闩 3），**板块腿不是死路径**——
实测行业分区分度正常（5.82 / 9.0 / 11.09 / 14.32），`>12.5` 判向上有效。

#### 12.11.2 W72/W73 口径开关（建议 5/7，历史口径记录）

W70 审计建议 5（大盘腿严格口径 + 指数滞后）与建议 7（85 阈值/资金门槛
重评 + 三级共振可过滤）以「**默认逐字段等价 W71 + 显式开关 + 金标对拍**」
落地；**W73 在此基础上把生产默认切换为严格口径 yearline / 阈值 80**（阈值
档位取 W72 唯一做过生产库金标对拍的 80）。不升 `RULE_VER`、不动综合评分
与三类信号；core 库级基线仍保留 `ma/85`（保护 W71/W72 共 53 项金标测试），
生产默认在 service 层 `PRODUCTION_DEFAULT_RESONANCE_OPTIONS` 切换，env 可逐项
覆盖或完整回退。

**开关**（service 层读 env → 注入 core，core 零 IO；未设 env 时走生产默认 **yearline/80**）：

| 变量 | 默认（生产生效） | 说明 |
|------|------|------|
| `MYSTERY_RESONANCE_MARKET_MODE` | `yearline` | `ma`=W71 现状（收盘 > MA20/MA60）；`yearline`=严格口径（站年线 MA250 且 MA5>MA20>MA60>MA250 多头顺次排列，<250 根判 unknown 不放行）= **当前生产默认** |
| `MYSTERY_RESONANCE_TRUE_THRESHOLD` | `80` | 真三振共振评分门闩（**W73 由 85 降到 80**）；只放宽/收紧「共振评分」这一道，不绕过 W71 高位等硬门闩（gates 为 all） |
| `MYSTERY_RESONANCE_CAPITAL_MIN` | `8` | 资金活跃隐含门槛（score ≥） |
| `MYSTERY_RESONANCE_CAPITAL_VR` | `1.5` | 资金活跃隐含门槛（量比 ≥） |
| `MYSTERY_RESONANCE_INDEX_MAX_LAG_DAYS` | 关闭 | 不设=只诊断不降级；设为整数 N 时，指数滞后个股 > N 天则大盘腿收紧为 unknown（绝不放行） |

```bash
# W73 起 yearline/80 已是生产默认，无需 env 即可生效：
czsc-mi scan --watchlist

# 如需回退到 W71 的 ma/85 基线（== core 库级基线），显式 env 覆盖：
MYSTERY_RESONANCE_MARKET_MODE=ma MYSTERY_RESONANCE_TRUE_THRESHOLD=85 \
  czsc-mi scan --watchlist --no-persist

# 建议 7：三级共振作为可过滤信号（默认可用，无语义变更）
czsc-mi scan --watchlist --signal three_resonance
```

**W74 网页配置（推荐路径）**：除 env 外，可在 Web「系统状态」页直接改这些参数
并一键还原默认值——底层即写入 `data/resonance_override.json` 覆盖层文件，
`resonance_options_effective()` 合并它（优先级 env > 覆盖层 > 生产默认），
无需改代码、无需重启服务；覆盖层文件也可能由任意已登录会话写入，属改变信号语义
的风险操作，面板已带风险提示，且每次改动因 `resonance_cache_tag()` 变化自动
触发旧缓存失效重建。

**关键前置事实**：生产库指数最新日常滞后个股 1-3 天（实测 2026-11-03
vs 2026-11-06，4000 只样本 `lag>3` 为 0），故滞后处理默认**只诊断**
（`共振口径` / `指数滞后天数` / `大盘腿降级` 三个纯增量字段），
设阈值后仅超限时收紧，不会误伤全部主流票。

**缓存键**：口径纳入 `analysis_cache` 键（W23「改任何一项必 miss」）。
默认（未设任何 env）tag 为空，既有缓存 100% 命中零失效；开启口径后
独立键空间，避免 ma 与 yearline 结果互相污染。

**对拍结论**（生产库 `sh.000001` 756 根 / 100 个滚动窗口）：
ma 判向上 52 窗口、真三振触发 17；yearline 判向上 43、触发 9（更保守）。
阈值 80/85/90 在 score 80~100 网格上触发 21/16/11。脚本
`/tmp/w72_replay.py` 纯只读。默认口径仍为 ma/85，未切换。

### 12.12 W75 超大池三浪收尾限流与进度可见（后台扫描卡顿修复）

W69 把三浪主升结论合并进 `scan_market` 的 results，收尾在逐票 `done=total`
之后执行且**不报进度**；全市场 5580 只时逐只查库+resample+评估 + O(C²)
相关性矩阵（纯 Python）耗时十几~25 分钟、内存 2GB+，页面停在 100%
「运行中」被感知为卡死。W75 从 service 层修复（core 零改动）：

| env | 默认 | 说明 |
|-----|------|------|
| `MYSTERY_SCAN_WAVE3_MAX` | 未设置 | 显式设置完全尊重；`0`=强制全量回退 W69 |
| `MYSTERY_SCAN_WAVE3_AUTO_TRIGGER` | 500 | results 超过此数才自动限流 |
| `MYSTERY_SCAN_WAVE3_AUTO_MAX` | 200 | 自动限流时评估按分降序前 N 只 |

- 仅「未显式设 MAX」+「超大池」触发自动限流，其余标「未评估」；
  自选股(168)/小池零变化；`wave3_portfolio.auto_limited` 与摘要行可观测。
- 收尾阶段 `progress_cb(k,n,stage)` 上报「收尾·三浪主升评估 / 写入扫描结果」，
  心跳保持满进度不回退；Web 后台任务区分逐票/收尾/疑似失联三态，
  超 600s 无更新给出清除按钮。
- 生产库只读实测：600 只 results 收尾 4.45s（限流评 200）；`MAX=0`
  全量 200 只 4.22s 与旧行为一致。详见 `docs/W75_后台扫描收尾卡顿修复.md`。

### 12.13 W76 网页可调三浪评估上限 + 结果列顺序

W75 的限流参数原本只能靠 env 改；W76 把它搬进网页，并统一运行时覆盖层。

**覆盖层**（`mystery/services/runtime_settings.py`，Web / CLI / 日报共用）：

| 文件 | env 重定向 | 说明 |
|------|-----------|------|
| `data/resonance_override.json` | `MYSTERY_RESONANCE_OVERRIDE` | W74 共振口径（W76 修复路径缺陷） |
| `data/scan_wave3_override.json` | `MYSTERY_SCAN_WAVE3_OVERRIDE` | W76 三浪扫描参数 |

- 优先级：**显式 env > 覆盖层文件 > 代码默认**；覆盖层为**稀疏 dict**（只存改过的键），
  故「一键还原 = 删除文件」，不会把默认值固化。
- 统一目录由包位置推导为绝对路径 `<repo>/data`；`MYSTERY_RUNTIME_OVERRIDE_DIR`
  可整体重定向（多实例/测试）。
- W74 缺陷：``Path("")`` 恒为 ``Path(".")`` 且为真，导致
  ``Path(env or "") or 默认路径`` 永远取前者；已改 `resolve_override_path()`。

**三浪面板字段**（「系统状态」页，作用于**下次扫描**，历史 job 不变）：

| 参数 | 生产默认 | 说明 |
|------|---------|------|
| `MYSTERY_SCAN_WAVE3` | `1` | 三浪策略开关 |
| `MYSTERY_SCAN_WAVE3_AUTO_TRIGGER` | `500` | 池 > N 只才自动限流 |
| `MYSTERY_SCAN_WAVE3_AUTO_MAX` | `200` | 自动限流时仅评估评分前 N 只（用户所称「评估上限」） |
| `MYSTERY_SCAN_WAVE3_STRICT` | `0` | 九铁律严格模式 |
| `MYSTERY_SCAN_WAVE3_MAX` | **未设置** | 显式上限：写 `0`=强制全量、写 `N`=固定前 N 只；留空才走自动限流 |

> 「强制全量」会跳过自动限流，全市场扫描可能重现 W75 卡顿（约十几分钟 / 数 GB 内存），
> 面板已带警告。`MAX` 一旦显式写入（含 `0`），自动限流即停用 —— 这是 W75 既有语义。

**结果列顺序**：Web 扫描表、真三振池、Excel 汇总、wave3 CLI 均改为
「序号 → **名称 → 代码** → …」（HTML 日报卡片原本即名称在前）。

详见 `docs/W76_三浪评估上限网页配置与列顺序.md`。

---

> 说明：本章为**会话产物全量索引**，收录 `/workspace` 下全部 174 份 czsc_mi 相关交付文档（含 170 份 Markdown、1 份 HTML 预览、2 份 Excel 样例、1 份数据基准）。每份给出核心结论与章节结构，完整正文见同名产物文件。


## 十三、全栈 Rust 重构（W195–W508）

> **W508（2026-12-04）· watchlist 全链路原生化，`scripts/` 全空（全栈纯 Rust 里程碑）**：
> 侦察纠正进度文档"watchlist_panel.py 仅理论回退"过时描述——11 个活跃 handler 调用，但
> `native_watchlist::run_watchlist` 对 10 子命令已 100% 返回 `Some`（含 native_tdx 3 子命令），
> Python 桥接为纯死代码。隔离数据对拍 12/12 OK（2 项 Rust 超集跳过：sec_type W267 增强、
> board 子命令 Python 不支持），过程中修正 `parse_incoming` 导入 JSON 时 `added_at`/`board`/
> `held`/`source_file` 保留口径偏差。删脚本 + `venv_python`/`watchlist_script` 死字段 +
> restart env，新增 `--watchlist-native` 诊断 CLI。O3 release 重启 PID 574700，HTTP
> watchlist 链路与相邻 API 全绿。**至此 Python 业务桥接 100% 全部下线，`scripts/` 无 .py
> 业务脚本——前端/后端/CLI/数据层/扫描内核/研判/自选股全栈纯 Rust**。详见
> `docs/W508_watchlist全链路原生化_scripts全空_自测交付.md`。
>
> **W507（2026-12-04）· 修复终止历史台账任务 HTTP 400**：台账中 W499 验证写入的
> `w499t001`（status=running、job_id=NULL）点"终止"/"删除"均返回 400——根因是
> `valid_task_id` 严格限定 8 位 hex（对齐 Python `_TASK_ID_RE`），与前端对所有台账行
> 渲染操作按钮的契约不一致。放宽为安全白名单 `^[A-Za-z0-9_-]{1,64}$`（兼容历史 id，
> 无 shell/pkill 正则元字符，`Command::arg` 传参无注入面），加契约测试；O3 实测终止成功
> （status→interrupted）、注入样本仍 400。详见 `docs/W507_task_id校验修复_终止历史台账.md`。
>
> **W506（2026-12-04）· market_detail 指数/板块研判原生化（最后一块活跃业务桥接下线）**：
> - 背景：W505 确认 `market_detail_panel.py`（指数 `analyze_index` + 板块 `analyze_sector`）是最后一块
>   活跃业务桥接。Rust 已有形态/强度分/年线能力，但缺「裸K线吸筹」（已有 `native_accum` 是基于个股
>   payload 的 result 推导，两套不同入口）。
> - 实现：
>   1. 新增 `mystery-core::accumulation`：逐字复刻 Python `analyze_accumulation`（`_series` 独立正有限过滤、
>      区间相对位置/回撤、vol_trend 25 根口径、amp20、纯价格阶段推断、`_grade` 打分、年线降级、
>      evidence/conclusion 文案逐字对齐、py_round 半进位偶）；3 契约测试。
>   2. 新增 `mystery-server::native_market_detail`：`analyze_index_native`（指数日K全量→年线/MA/涨跌/
>      日周K形态/吸筹）、`analyze_sector_native`（板块K线→价格面+强度分+形态+吸筹+强相关个股 Pearson topN）。
>      关键口径：板块周K `resample("W-FRI")` 保留任意根数周、指数周K过滤短周（`keep_short` 区分），
>      形态周线日期按 W-FRI 周五日历日改写。
>   3. handler 从 Python 子进程切 `spawn_blocking(native_market_detail::market_detail)`；加诊断 CLI；
>      删 AppState `market_detail_script`；`git rm scripts/market_detail_panel.py`。
> - 验证：金标 4 指数+3 板块（`fixtures/w506_*.json`，14/17 键）逐字段 diff=0（首轮板块 881101
>   周K 1 处差异经短周口径修复归零）；`cargo check -p mystery-server` 通过、core --lib 35 passed、
>   server bin 54 passed；O3 release 编译 + 干净重启（PID 564765，health 200）、HTTP index/sector
>   两链路实机一致，相邻 API 无回归。**至此 Python 业务桥接 100% 全部下线**。
>   产物：`docs/W506_market_detail指数板块研判原生化_自测交付.md`。

> **W505（2026-12-04）· 下线已原生化死桥接**：全仓逐函数侦察确认进度文档"桥接清单"描述过时——
> config 走 `native_config`、watch_rules/comment 走 `native_data::run_*`、stock_detail/report_context/
> analyze_live 桥接函数已不存在，6 脚本均为确定死代码（无 Rust 调用、无 cron/systemd 引用）。
> 下线 6 脚本 + 4 Rust 死函数（`run_stock_detail_script`/`run_config_script`/
> `run_watch_rules_script`/`run_comment_script`）+ 6 AppState 死字段，零功能变化（活跃 handler 未动）。
> 真实剩余活跃业务桥接 = `market_detail_panel.py`（指数/板块研判）；watchlist 仅 3 外部数据源
> 子命令理论回退（native_tdx 已覆盖）。`cargo check --workspace` 通过、core 17 二进制/server 54 passed。

> **W504（2026-12-04）· 个股分析实时兜底三项精修（行业源 / financial / 精度）**：
> - 背景：W503 实时兜底对拍遗留 234 处差异，逐条归类为行业源连锁 112 / financial 结构 90 /
>   精度 18 / chip+换手率边界 14。发现 financial 中文键是真实生产 bug——前端 W496 已按小写键
>   `jfmt("roe")` 渲染，实时兜底财务实际显示为空。
> - 实现（全部仅 `full_daily=true` 实时兜底生效，快照/bg/top10 零变化）：
>   1. 行业源：`native_sector::resolve_primary_industry` 改 `pub(crate)`，`live_payload_ex` 用
>      `is_primary=1` 一级行业 name/score/up 注入 PayloadInput，替换概念板块名（消除连锁 112）；
>   2. financial：SQL 补 `net_profit/divid_cash`，输出 Python `get_financial` 小写键契约（消除 90）；
>   3. 精度：顶层 `turnover_20` 在 accum 前 round 4、`macd.cross` 空串不输出（消除 18）；
>   4. chip 趋势补齐：近10/前10 换手均值判趋于集中/分散，详情 1→2 条；W489 全 0 分支不变；
>   5. 换手率 NULL 口径：`build_series` turn<=0 置 null，`adaptive_lookback`/chip 均值排除 0
>      （Rust 数据层把 NULL 洗成 0，Python pandas mean 跳 NaN）；920839 avg 1.21→1.28、adaptive_n 58→55。
> - 对拍：234→**8**（96.6% 收敛），600519 零差异；剩余 8 为 MA20 精度 3 / 000690 周线锚定 1 /
>   920839 turnover MA 4（浮点 display 边界，非计算引擎错误）。
> - 验证：cargo check 通过；mystery-core 17 测试二进制全 ok；mystery-server 54 passed；
>   W504 新增 2 契约测试通过；O3 release + 重启（PID 544569, health 200）；HTTP 无快照 source=live
>   （一级行业银行/小写 financial/chip 趋势/macd 无 cross/turnover round4）、有快照 source=snapshot 42 键零变化。
>   产物：`docs/W504_个股分析实时兜底三项精修_自测交付.md`。

> **W503（2026-12-04）· 个股分析实时兜底原生化（去 analyze_live_panel.py 桥接）**：
> - 背景：`/api/stock/analyze-live` 快照路径已原生，快照未命中时仍调 Python 子进程
>   `analyze_live_panel.py analyze`（`analyze_one_stock` 现算）——个股分析链路最后一块桥接。
> - 根因发现：Python 现算读全量日K（n_bars≈2400），Rust `live_payload`（W498 bg 快路径）
>   用 LIMIT 300，直接切换致 candlestick/chan/platform 派生字段全错位（首版 diff 1164）。
> - 方案：`live_payload_ex(full_daily)` 参数化（bg/top10=300 零变化，实时兜底=全量）；
>   `live_payload_for_analyze` = 全量现算 + accum + sector enrich；handler 改 spawn_blocking；
>   新增诊断 CLI `--analyze-live-native`。
> - 对拍：生产桥接现算 5 股金标（21 顶层字段，148K fixture），逐字段 diff 1164→234；
>   核心计算字段（mystery 9 区核心/chan/candlestick/score 引擎/turnover）对齐。
>   已知边界：行业源 80（Python 网络概念板块 vs Rust 行业表 W254）、financial 结构 90
>   （ths 小写键 vs 快照大写键）、精度/格式 64。
> - 验证：cargo check 通过、结构测试 1 passed、O3 release + HTTP 实机（无快照 source=live 21 键、
>   有快照 source=snapshot 零变化）。产物：`docs/W503_个股分析实时兜底原生化_自测交付.md`、
>   `fixtures/w503_analyze_live_gold.json`、`scripts/_verify/`。

> **W502（2026-12-04）· 下线 sector_scan_panel.py 桥接残留**：
> - 背景：W498/W499 已把板块扫描 `stocks`/`top10`/`bg` 三子命令全部迁到原生 `native_scan`，
>   脚本 `scripts/sector_scan_panel.py` 与 Rust 侧 `run_sector_scan_script` 成为死代码。
> - 侦察：Rust 侧零调用者（已标 `#[allow(dead_code)]`）、Python 仓零引用、生产 crontab/systemd 零引用、
>   脚本仅 `rust/scripts/` 一份；结论可安全下线。
> - 实现：`git rm scripts/sector_scan_panel.py`；`main.rs` 删除 4 处残留（AppState 字段、
>   `MYSTERY_SECTOR_SCAN_SCRIPT` 初始化、构造字段、`run_sector_scan_script` 函数），
>   保留仍被 handler+单测使用的 `valid_sector_name`。
> - 验证：`cargo check -p mystery-server` 通过（0 error，无新增 warning）；残留引用 grep=0。
> - 产物：`/workspace/docs/W502_下线sector_scan_panel桥接_自测交付.md`。
>   板块扫描链路全量去 Python 桥接；对拍基准已固化为 `fixtures/w501_*.json` 金标。

> **W501（2026-12-04）· wave3/wave3_portfolio 组合引擎按扫描池重算**：
> - 背景：W499/W500 确认的唯一残留差异——bg/top10 直接取全市场 `market` 快照，
>   `wave3_portfolio` 是全市场 5585 只的组合摘要（portfolio_risk=84635.01 /
>   scale_down=0.7089），未按当前板块池（17 只）重算；Python `attach_wave3_to_results`
>   每次按池逐票 evaluate + 组合。
> - 实现：`mystery-core::wave3` 新增 5 函数（`resample_bars` W-FRI/ME、`daily_returns`、
>   `compact` 17 字段、`portfolio_summary` 15 字段、`evaluate_portfolio_from_rows` 编排入口），
>   复用 W245 已对拍的 `evaluate_portfolio` 纯函数；两次 evaluate_portfolio（首次空 returns
>   识别候选、二次按候选收收益序列重算相关性/风险/缩放），对齐 Python W88 流式语义。
>   `mystery-server::native_scan` 新增 `wave3_config`/`wave3_full_daily`（全量日 K）/
>   `recompute_wave3_portfolio`，在 `scan_top10_native` 与 `bg_sector_scan` 落库前原地回填
>   `wave3`+`wave3_portfolio`；`MYSTERY_SCAN_WAVE3=0` 可关闭，失败保留快照值。
> - 自测：生产 venv 导出两份金标（17 只板块池 candidates=0 + 16 只真实候选池 15 候选、
>   scale_down=0.7089）；`w501_wave3_portfolio_gold` 3/3 summary+compacts 逐字段 diff=0；
>   `wave3_gold` 5/5 无回归、`native_scan` 2/2、`cargo check --workspace` 通过、O3 release 编译通过。
> - O3 生产：跑 `--bg-sector 881167` → job28 n=17，pool_size 从 job27 的 5585 纠正为 17，
>   scanned=17/failed=0/scale_down=1.0，wave3 compact 与 Python 金标 `diff keys: []`。
> - 产物：`/workspace/docs/W501_wave3组合引擎按池重算_自测交付.md`、金标
>   `crates/mystery-core/tests/fixtures/w501_wave3_{sector,candidates}_gold.json`。

> **W267（2026-12-03）· 板块/指数支持加入自选与观测条件（可检测）**：
> - 触发：用户「板块和指数 支持加入自选和观测条件」；确认口径：加入+可检测、板块用通达信 tdx_880xxx。
> - 诊断：观测条件前端虽已支持 stock/index/sector/etf 四种 sec_type，但联想走 `/api/stock/search`（仅个股）且选中硬编码 `|stock`；检测引擎 `closes_for` 只读个股表，板块 K 线在 `sector_kline`（sector_code=tdx_880xxx，trade_date 列）取不到。自选股 `normalize_symbol` 只认 6 位 A 股数字，拒绝 tdx_ 与指数代码。
> - 修复：①`native_watchlist` 新增 `symbol_kind()`（对齐前端 detect_kind：板块 tdx_881/884 与 tdx_880 前缀、指数 sh.0/sh.3/sz.39），`normalize_symbol` 保留板块 tdx_880xxx 与指数 sh.000001 原格式不误转 A 股，load_items/add 输出并写 `sec_type`；②`native_watch_check::closes_for` 板块分流查 `sector_kline`（daily 直读、weekly 按自然周 strftime('%Y-%W') 取周末收盘、30m/60m 板块无数据返回空），指数走现有 stock_kline_data（sh.000001 已有 735 根）；③前端观测联想切 `/api/search/all` 并按 item.kind 写 sec_type（板块/指数保留 code 原格式），指数/板块分析区新增「加入自选」按钮复用 on_toggle_watch。
> - 自测：`cargo test -p mystery-server --release w267` 1/1 PASS（板块/指数/个股归一与类型判定、平安银行000001.SZ不误判为指数）；全量 workspace 测试全绿（mystery-server 50 项）；wasm check 通过。生产验证见交付文档。
> - 口径：指数 sh.000001 与个股表同表，检测零改动即取到；板块 tdx_880xxx 按通达信二级行业 34 个（W262b 口径），30m 板块无数据属设计边界。交付 `W267_板块指数加入自选与观测条件_自测交付.md`。



> **W266（2026-12-03）· 自选股持仓/子目录写开关恢复 + 子目录读兜底修复 + 30m K 完整性核查**：
> - 触发：用户「自选股支持标记持仓，支持建立子目录，检查板块和自选股的 30k 完整性」。
> - 诊断：持仓标记(`/api/watchlist/hold`)、子目录建立(`/api/watchlist/board`)代码与 UI 均在（W113/W219/W226/W253），但生产 `MYSTERY_WRITE_ENABLED=0` 使所有写 API 被 `write_guard` 拦截返回 **403** —— 这才是功能不可用根因。另发现 `/api/watch/boards` 返回空 `boards:[]`：W233 原生重构 `native_data::board_symbols_map` 只读 `tdx_boards.json` 快照，O3 无此文件，漏了 W226 的 watchlist `board` 字段兜底（Python 桥接脚本有但已随原生化失效）。
> - 修复：①生产写开关 `MYSTERY_WRITE_ENABLED` 0→1，继承 12 项原 env 优雅重启（PID 1598871，health `write_enabled=true`）；②`native_data.rs` 新增 `boards_from_items()` 纯函数，`board_symbols_map` 在快照目录成分为空时回退 watchlist `board` 字段反查；③新增 3 条单测 `w266_boards_from_items_*`。
> - 自测：`cargo test -p mystery-server --release w266` 3/3 PASS；全量 workspace 测试全绿；持仓/子目录写闭环 HTTP 200 且 watchlist.json sha256 逐字节恢复（`1d7aed5b…`）零残留。
> - 30m K 核查结论：**在册自选股完整**（249/252 只 ≥295 根、更新至 12-02；5 只旧权重股 85 根停在 11-20，已不在当前自选股，属历史残留）；**板块设计上无 30m K**（`sector_kline` 仅日 K，722 板块、2025-01-02→2026-12-02、更新完整），`stock_kline_min30` 为自选股专用，板块 30m 不在原版口径内。
> - 遗留：`systemd/mystery-rust.service` 仍为 `MYSTERY_WRITE_ENABLED=0`（当前进程为手动 nohup 不受影响；将来若切 systemd 需同步改 1）。交付 `W266_自选股持仓子目录写开关与30mK完整性_自测交付.md`。


> **W265（2026-12-03）· Excel 报告「板块分析」缺失修复（Rust 回退最新日报）**：
> - 触发：用户反馈「excel 报告中没有板块分析」，场景确认 ①网页板块分析页空白 ②下载 xlsx 缺板块 sheet。
> - 诊断：生产日报 `每日股票分析报告_YYYYMMDD.xlsx` 含完整 4 sheet（行业板块 14 列/74 板块+强相关个股），但生产无 `扫描报告_job*.xlsx`；Rust 的 `/api/scan/reports` 与 `native_report::context()` 只认 job 专属文件名，缺 Python W162 `_daily_report_path()` 回退 → 台账无 Excel 链接、板块分析页对所有 job 返回 `no report`。另发现个股代码正则只认 `600519.SH`，日报 `sz.300364` 写法会被整段过滤。
> - 修复：①`scan_reports_handler` 无 job 报告时回退 mtime 最新正式日报（排除回放，`job_id=0,fallback:true`，读 `MYSTERY_OUTPUT_DIR`）；②`native_report::context` 同样回退并新增 `is_stock_code()` 兼容 `sz/bj/sh.NNNNNN` 两种写法，响应带 `fallback`；③前端 `match_report_links()` 三处复用（ScanDetailView 下载区 + TaskPanel 两行），优先 job 专属、无则回退。零改评分/信号/扫描内核/DB 表。
> - 自测：`cargo test --workspace --release` 全绿（100 项，含新增 `w265_stock_code_both_formats`），wasm check 过；生产验证见交付文档。
> - 边界：某 job 无专属报告时指向「当前最新日报」（Python W162 同款语义，非 job 级精确对应）；「4」选项待用户补充。交付 `W265_Excel报告板块分析缺失_回退最新日报修复_自测交付.md`。

> **W264（2026-12-02）· 网络板块信息层落地（injoyai/tdx 替代 tdx_local）**：
> - 承接 W263 验证结论，真正落地到生产四件套：①网络服务常驻（:18081，Go injoyai/tdx，cron 自愈）；②数据落库 `tools/sync_tdx_info.py` → 独立新表 `tdx_sector_meta`(604)/`tdx_stock_industry`(5671)/`tdx_sector_members`(41448)，source=injoyai_tdx 零污染；③Rust server 新增 `/api/tdx/sectors`、`/api/tdx/sector/stocks`、`/api/tdx/stock/industry`（行业板块按 Ref T码前缀反查成分）；④前端板块钻取页新增「通达信网络板块」区块（177 chip + 点击看成分）。
> - 基线纠正：完整代码在远端 main(d5f0f93)，O3 本地原在旧骨架 rust_main(46f157b)，fetch 后切回 main 恢复。Rust 工程在 `rust/` 子目录。
> - 验证：cargo check server/web wasm + release build 全过；server 重启 PID 1532908 health 200；三接口 200（煤炭880301=32只、000690=T010202/X620102）；原接口零回归；strength/tdx 34行 ths=0；无头浏览器 177 chip+32成分+JS错误0，截图 `W264_网络板块信息层落地_生产验证.png`。
> - 边界：零侵入旧 ths 链路，tdx_local 自选股导入保留；同步脚本/网络服务守护未接每日自动更新。交付 `W264_网络板块信息层落地_自测交付.md`。

> **W263（2026-12-02）· injoyai/tdx 网络直取板块信息可行性验证（用户"网上能取就不用 tdx_local"）**：
> - 触发：用户发 injoyai/tdx 的 README 并明令「如果可以从网上获取板块信息，就不要使用 tdx_local」。
> - **结论成立**：injoyai/tdx（Go，MIT）经通达信服务器协议直取，内置 HTTP 服务一套覆盖信息层+行情层：`/tdx/zs` 604 条板块名↔880代码、`/tdx/hy` 5671 只行业归属、`/block/data/index?file=block_gn.dat` 269 概念板块(种业880710=13成分)、`/spblock` 36 大型指数；行情 `/index/day?code=sh881109` 收 534.21 元。3 主机交叉一致。
> - **身份再坐实**：604 条 88xxxx 只有 880 系列、无 881109/881102，印证 W260 代码体系碰撞铁律。
> - **落地注意**：`httpserver.Default()` 启动拉全市场代码表会超时，预置 `tdx.DefaultCodes=tdx.NewCodesBase()` 空壳可绕过（已实测 18081 health 200）；指数 Close 为元×1000，落库前 /1000；行情层仍走现 tdx-api，本服务只补信息层。
> - **决策**：信息层方向从 tdx_local 本地文件切到 injoyai/tdx 网络服务，tdx_local 降级兜底；未改业务代码（技术验证轮）。交付 `W263_injoyai_tdx网络板块信息验证_自测交付.md`。
> - **环境提示**：当前 O3 `czsc_mi_rust` 为骨架 HEAD `46f157b`，本地 `/workspace` 为纯文档区非 git 仓；W262b 的代码改动环境已被重置，代码落地需在新会话重建基线后分批实施。

> **W262b（2026-12-02）· 板块强度表切换通达信标准行业（去掉 ths 同花顺）**：
> - 触发：用户「板块强度表……怎么还有 ths 的板块」——生产强度表 709 行全是 ths_(389)+.TI(320) 同花顺口径，与 W260/W262 方向冲突。W262 只验证行情可行、未落地改表。
> - **改动**：①数据同步 `sync_industry_kline.py` 从 tdx-api 取 34 个二级行业 880 指数日K（100根），以 `tdx_880xxx`+`source_type=tdx_api` 落 `sector_kline`（34/34 成功/3400 行，零 schema 变更）；②后端 `data.rs` 新增 `industry_kline_recent()`、`sector_kline_code()` 识别 tdx_ 前缀；新增 `/api/sector/strength/tdx`（复用 `industry_score` 同口径，source=tdx_api:880，原 ths 接口保留）；③前端强度表改调新接口、标题改通达信标准行业、增「最新点位」列。
> - **验证**：本地 cargo check server/web wasm 通过、48 测试全绿；O3 aarch64 cargo build + trunk build EXIT=0（新 wasm `53f0e1e3`）；server 重启 PID 416086→436300 继承 12 env、health 200；新接口 n=34 且 **ths_ 前缀=0**、钻取 bars 正常；无头浏览器 has_ths_text=False、34 行、JS 错误 0。截图 `W262_板块强度表生产验证.png`。
> - **边界**：仅切「板块强度表」一处，`/api/sectors` 板块清单/板块分析/扫描报告仍走 ths（彻底屏蔽待后续分批）；三级 76 行业未纳入；同步脚本未接 cron。
> - **提交**：本地 `fdcf71a` → O3 `71821e1`（tree `e940fe55` 一致）；交付 `W262b_板块强度表切换通达信标准行业_自测交付.md`。

> **W262（2026-12-02）· 行业板块行情获取验证（tdx_local 分类 → tdx_api 行情闭环）**：
> - 触发：用户「这些都是自选的，不是标准的」「能获取到行业板块的行情吗？」——澄清 W261 的 57 个 blocknew 是自选组，改查**标准行业板块**行情。
> - 结论：**能获取，34 个标准二级行业板块 100% 全覆盖**。链路 `tdx_local(tdxhy.cfg T码+成分股) → tdxzs.cfg(T码→880指数映射) → tdx_api(/api/index 880指数行情)`，严格符合 W260 铁律（信息走 tdx_local、行情走 tdx_api、用通达信原生 880 段，不碰同花顺 881xxx）。
> - **关键映射表**：zz 的 `/mnt/new_tdx/T0002/hq_cache/tdxzs.cfg` 第2列=880指数代码、第6列=行业T码，与 `tdxhy.cfg` 天然对齐（`电气设备|880446|2|1|1|T0706`、`银行|880471|...|T1001`、`半导体|880491|...|T1203`），无需手工映射。
> - 实测：34 个二级行业 T码在 tdxzs.cfg 全部命中（0 遗漏）；34/34 个 880 指数行情可从 O3 tdx-api 取到（100 根日K，最新 2026-12-02 收盘），30分钟K同样可取；价格×100。
> - 防串味对拍：银行880471 vs 成分股相关 0.837、半导体880491 0.673、电气设备880446 0.592，走势吻合，无 W260 代码碰撞问题。
> - 三级细分 76 个也有指数（化工原料 T020401→880336 等）。落档：`/workspace/W262_行业板块行情获取验证_自测交付.md`、`zz_tdx_标准行业板块.json`（111 行业/5591 成分，md5 `5e6b0c4e…`）已同步三处 docs。未改业务代码。

> **W261（2026-12-02）· 从 zz 获取 tdx_local 板块信息（屏蔽同花顺板块/指数 · 第一步）**：
> - 触发：用户「屏蔽同花顺指数和板块，通过 tdx local 获取，先从 zz 上获取 tdx local 板块信息」。承接 W260 铁律。
> - 本轮定位：分步走第一步——从 zz 真相源取 tdx_local 板块信息并落档；**未改业务代码**。
> - zz 连接：经 O1 跳板 `ssh -i /root/.ssh/id_ed25519 -p 10022 ai_runner@o1.zzhappyxiaowu.dpdns.org`（hostname=zeng）；zz 域名仅 IPv6 不可直连。数据目录：行情 `/mnt/new_tdx/vipdoc`、板块 `/mnt/new_tdx/T0002/blocknew`。
> - 取数口径：用**原版** `mystery/adapters/tdx_local.py` 的 `list_blk_files`/`_board_name_of`/`parse_blk_file`（零偏差），231 个 blk 文件 → **57 个非空板块、2303 条成分股**（SH 1097/SZ 1192/BJ 14）。板块名为 `blocknew.cfg` 真实展示名（DL-S→电力-算），成分股为内部格式 `600519.SH`。
> - 样本：SB1(470)/1023三振(299)/自选股(112)/电力-算(48)/持仓股(7)；`电力-算` 与生产 watchlist 的 `board:["电力-算"]` 对得上，口径正确。
> - 产物：`/workspace/zz_tdx_local板块信息.json`（33778B，md5 `bba1c4d2…`）+ `/workspace/W261_从zz获取tdx_local板块信息_自测交付.md`。
> - 后续切换方案（待确认分批实施）：板块清单/成分改读 tdx_local 快照；板块强度需先建「tdx_local 板块↔通达信指数代码」映射（多数自定义板块无对应指数 K 线，禁止按数字套 sh881xxx，W260 铁律）；指数页走 tdx_api `/api/index` 带来源标记。
> - 自测：原版逻辑解析、关键板块抽检、JSON 校验通过；未改业务代码零回归；zz 数据只读未改。

> **W260（2026-12-02）· 881109 代码体系碰撞重大修正（同花顺 vs 通达信）**：
> - 触发：用户连续三轮坚持「881109 在通达信是**种子**板块」，本轮明确板块名="种子"。**推翻 W258 方案 A 与 W259「881109=化学制品」结论**——用户正确，我前两轮错。
> - **真相：同花顺与通达信 881xxx 是两套独立编码，数字相同、板块含义不同（代码体系碰撞）**。同花顺 881109=化学制品（czsc_mi 生产库口径），通达信 881109=种子/种业板块。
> - 决定性证据（方法论：走势相关性对拍，非点位比较）：底层源码 `protocol.AddPrefix` 只补市场前缀、无跨体系映射，`sh881109` 取的是通达信主站原生 881109；相关系数——`sh881109` vs 8 只种业股平均 **0.718**（隆平高科 0.788/登海种业 0.803/丰乐种业 0.778 等）、vs 6 只化工股平均 **0.309**、vs 通达信种业指数 `sh880710` **0.9674**、vs 同花顺化学原料 `sh881108` 0.499。公开资料印证：证券日报「通达信种业指数 880710」、同花顺复盘「化学制品 881109」。
> - **作废项**：W258 方案 A（用 `sh881xxx` 补同花顺板块 K 线）作废——`sh881102` 对拍养殖股仅 0.283、非养殖业；`sh881109` 是种业 K 线，直接落库会把种业串到化工板块（`sector_kline` 静默污染，比取不到数更危险）。W259「点位实证 881109=化学制品」作废。
> - tdx-api 可用边界：个股 K 线（股票代码两体系通用）✅、通达信自己板块指数（须标注通达信口径）✅；同花顺 881xxx 板块 K 线 ❌（代码碰撞）、板块成分股 ❌（容器无接口，用生产库 `stock_sector_rel`）。
> - 同花顺 881xxx K 线正确补法：首选同花顺扶摇 `index-historical`（W255 已验证日K在线 39 根，口径一致）；备选须先建「同花顺板块名↔通达信 880/881 代码」映射（按成分股重叠度，非代码数字）且落库留来源标记；**禁止按相同数字直取**。
> - 自测：13 只个股 + 8 个板块指数对拍，样本 3500+ 交易日，统计显著可复现；未改业务代码零回归；探针归档 `W258_探针/`。
> - 产物：`/workspace/W260_881109代码体系碰撞重大修正_自测交付.md`。

> **W259（2026-12-02）· 通达信板块列表与成员股获取验证（tdxhy.cfg / block_*.dat）**（⚠️ 部分结论已被 W260 修正）：
> - 需求：用户问「881109 化学制品是通过同花顺的板块，在通达信中是种子板块，能否通过 tdxapi 获取到板块列表和成员股」。承接 W258（K线已验证通），本轮验证板块清单+成分股层。
> - 需求：用户问「881109 化学制品是通过同花顺的板块，在通达信中是种子板块，能否通过 tdxapi 获取到板块列表和成员股」。承接 W258（K线已验证通），本轮验证板块清单+成分股层。
> - **结论（经用户指正后复核修正）：tdxapi 容器取不到板块/成分股（无接口、Go 库未实现）；pytdx 板块文件协议能取通达信概念/风格/行业分类板块及成分股，但不覆盖 881xxx 指数板块（881109 等只能从主站取 K 线、成分股用生产库）。**
> - **修正1**：原结论「881109 不在通达信体系」错误——W258 已证 `sh881109` 能取完整 K 线，"板块文件里找不到"≠"通达信没有"，只是 pytdx 本地板块文件不覆盖 881xxx 指数板块。
> - ~~**修正2（881109 身份）**：点位实证——通达信 `sh881109` 最新 5342.1 点、同花顺 881109 化学制品 5424.64 点（同一板块）；通达信种业指数约 1535 点。故 **881109=化学制品（非种业）**，用户软件里看到的"种业/种子"应为另一板块。~~ **【W260 作废：点位比较方法论错误，`sh881109` 经走势对拍确系通达信种业板块，用户正确】**
> - 容器无能力：30 个固定路由无板块接口；Go 协议层有 `KMSG_BLOCKINFO` 常量但无实现（protocol/ 无 model_blockinfo.go）。
> - pytdx 能读（已跑通）：`get_block_info_meta/get_block_info` 两条老协议命令仍有效（区别于 W258 bars/quotes 失效）——`tdxhy.cfg`(150690B) 解析出 111 个通达信行业(T码)/5592 股；`block_zs.dat`(117)/`block_gn.dat`(269)/`block_fg.dat`(161)/`block.dat`(100) 用 `BlockReader` 解析出板块名+成分股清单。关键 bug：内置 `get_and_parse_block_info()` 抛 `unpack requires 4 bytes`（老解析器跟不上），绕过法=分块拉字节（单次上限 60000）+ `BlockReader().get_data(bytearray, GROUP)`。
> - 881109 甄别：881xxx 指数板块不在本地板块文件；`tdxhy.cfg` T020401（262 只）与库内 881109（184 只）重叠 118——通达信 T 码与 881xxx 高度相关但非一一对应。生产库 `stock_sector_rel` 49356 行已含 881109=184/881102=36 成分，原版 sector_analysis「强相关个股」即读此。
> - **种业板块**：`block_gn.dat` 有「种业」概念板块 13 只（000713/000998/002041/002385/300087/600313/600354/300189/920087/920403/920866/600371/600359）；tdx-api `/api/search?keyword=种业` 只返回名称含"种业"的 6 只股票、非板块成分接口。
> - 方案：881 板块成分股直接用生产库 `stock_sector_rel`（零外网依赖），不要走通达信板块文件（体系不匹配+协议部分失效）；如需通达信概念/风格板块成分才用本轮 pytdx 法（Rust 需实现二进制解析，成本中等）。
> - 自测：4 板块文件 meta+全量拉取+BlockReader 解析+2 个 881 板块成分交叉比对，结论稳定；未改业务代码零回归。
> - 产物：`/workspace/W259_通达信板块列表与成员股获取验证_自测交付.md`。

> **W258（2026-12-02）· 881102 通达信行情源直连验证（30分钟K / category=2）**：
> - 需求：用户判断「已在用通达信体系 881102，上游大概率有通达信行情源，只是 tdx-web 网关限制代码规则；用 Python 脚本直连主站测 881102 的 category=2（30分钟），能通则改造成本最低、代码体系最一致」。
> - ~~**结论：方向正确，但最低成本方案比写 pytdx 脚本更省事——O3 现成 tdx-api 容器（stock-web，Go，:8080）已跑通 881102 的 30 分钟K，Rust 侧只需 HTTP 调用它**。老式 pytdx TCP 二进制协议直连公共主站已失效，不要走这条路。~~ **【W260 修正：数据源层验证成立（容器可取 K 线、老 pytdx 失效），但「881102=养殖业/881109=化学制品、可用 sh881xxx 补同花顺板块」的身份对应与方案 A 作废——代码体系碰撞】**
> - 失败路径（已排除）：本地 pytdx 1.72 / O3 tdxpy 0.2.7 + mootdx 0.11.7，多主站（180.153.18.170 / 115.238.* / 60.191.* 等）TCP 可达但——`get_security_count` 返回过期缓存（24850/28003）、报价空、K线解析失败 `unpack requires a buffer of 4 bytes`；连 000001/600519 基线股都取不到。根因：通达信老式 TCP 二进制协议已升级，pytdx/tdxpy 解析器跟不上。
> - 成功路径（推荐）：O3 运行中的 `/home/ubuntu/stock/tdx-api/stock-web`（Go + `github.com/injoyai/tdx/protocol` 新版协议，多主站轮询）——原版 `tdx_api.py` 正是其客户端。实测：日K全量 `/api/index/all?code=sh881102&type=day` 3802 根（2011-01-04~2026-12-02）；**30分钟 `/api/index/all?code=sh881102&type=minute30` 3966 根（2024-11-18~2026-12-02 今日实时）**；5/15/60分钟、周/月全支持；`sh881109`（化学制品）同样可取——W255 过滤的 20 个无K线板块可借此补齐。
> - 关键格式：正确代码 `sh881102`（小写前缀+6位）；`881102`/`881102.TI`/`sh.881102`/`sz881102` 全失败。价格×100（厘值，Close=402340→4023.40）。881102=sector_meta 中养殖业，OHLCV 核对连续合理。
> - 方案建议：A（推荐）Rust 侧 HTTP 调 O3 现有 tdx-api 容器——零新增协议/Python 依赖、与现有数据源层同构、成本最低；B 写 pytdx 脚本不可行（老协议失效）；C Rust 原生复刻 TCP 协议成本高无必要。落地要点：code 归一（`881102.TI`→`sh881102`）、周期映射 `minute30`、价格/100、复用 `upsert_sector_kline()` 补 20 板块、时区按北京时间（W39 口径）。本轮仅验证未改代码。
> - 自测：2 协议栈 × 5 主站 × 4 标的 × 2 周期 + tdx-api 7 周期 × 2 全量接口，结论稳定可复现；探针留存 `tdx_probe/`；未改业务代码零回归风险。
> - 产物：`/workspace/W258_881102_通达信源直连验证_自测交付.md`。

> **W257b（2026-12-02）· 观测条件编辑改为结构化表单 UI（纯前端）**：
> - 需求：用户反馈「观测条件没有提供编辑 UI，是文本的」——原条件编辑是 textarea 手写 JSON 数组，无字段提示/校验。
> - 实现：新增 `WrCondFields`（8 组 Copy 信号数组）+ `wr_ops/wr_build_cond` 等；条件 textarea 改为结构化表单——指标(ma/macd/bias)、级别(daily/weekly/30m/60m)、操作按指标联动（ma=站上/跌破/金叉/死叉、macd=金叉/死叉/零轴上/零轴下、bias=大于/小于）、参数按指标切换（ma 金叉/死叉显示 N/N2、macd 显示 fast/slow/signal、bias 显示 N/阈值%）、理由输入、增删条件行(1–8)、保存前即时校验（字段/范围对齐后端 `wr_encode_payload`），对齐原版 Streamlit `_cond_editor`。标的仍为文本行（带首字母联想），未改。
> - **关键 bug**：首个部署出现整页搜索失效+按钮 DOM 错位——Leptos `view!` 把属性值里的 `>=`/`<=` 误当标签边界（`disabled=move || cond_count.get() >= 8` 解析成 `disabled="8"` 并把 `on:click=...` 当文本），连带破坏组件模板致「名称/代码/首字母查询」失效。修复：模板内比较改 `==`/`.min()`/`.max()`（本地 `94ba3cc`/O3 `9d9f6d6`）。
> - 自测：3 个单测全绿（算子映射、字段按指标构建、非法值拒绝）；wasm check 通过；生产浏览器实测——搜索 `000690`/`bxny` 均联想「宝新能源(sz.000690)」且能进详情、按钮 DOM 干净 disabled=false、macd/ma 参数联动正确、增删条件 1→3→2 正确、JS 错误 0；截图 `W257b_结构化编辑器_修复后.png`。
> - CI/O3：本地 `355bbb6`→`94ba3cc`→O3 `3145545`→`9d9f6d6`（tree 逐次一致）→ push 远端 main `515f7a0..9d9f6d6`；CI run `46813173064`（#50）**completed success**；O3 trunk build EXIT=0，纯静态资源更新 server 无需重启 health 200。
> - 产物：`/workspace/W257b_观测条件结构化编辑UI_自测交付.md`。

> **W257（2026-12-02）· 个股详情「加入自选」失败修复（代码格式归一 + 错误提示顺序）**：
> - 现象：宝新能源（000690.SZ）2026-12-01 详情页点「☆ 加入自选」报 `操作失败: EOF while parsing a value at line 1 column 0`。
> - 根因三层：①前端 `code` signal 来自搜索联想/扫描跳转，值为内部格式 `sz.000690`（生产 `/api/search/all?q=sz.000690` 实测返回 `code:"sz.000690"`），未归一就 POST；②后端 `normalize_symbol` 只认 `000690.SZ`/`sh600519`/纯6位，不认 `sz.000690` → `Err` → 400 空 body；③`fetch_post` 先解析 JSON 再判 `resp.ok()`，空 body 触发 serde EOF 误导。附带：`check_watch` 同样未归一，已在自选的股票仍显示「加入自选」（生产 000690.SZ 记录 `source:tdx_local`/`board:["电力-算"]`/`added_at:2026-11-05`）。生产日志铁证：`[wl-native] 无法识别股票代码: sz.000690 args=["add", "sz.000690", ...]`。
> - 修复：前端 `check_watch` 与 `on_toggle_watch` 统一用 `market_code()`（`sz.000690`→`000690.SZ`）；`fetch_post` 先判 HTTP 状态再解析、空 body 报 `http 400`、非空透传 `error/message`；后端 `normalize_symbol` 新增小写交易所前缀格式分支（`sz.000690`/`sh.600519`/`bj.430047`）。新增单测 7 合法格式 + 1 非法拒绝。
> - 自测：后端单测 1 passed；wasm check 通过；生产 API `sz.000690`→200 且幂等（`symbol:000690.SZ,total:257`）、`abc.000690`→400；Playwright 走用户原路径（个股分析→输 `sz.000690`→点联想「宝新能源」）验证按钮正确显示「⭐ 已自选·点击移出」，移出/加入闭环均成功、提示正确、EOF 不可见、JS 错误 0；watchlist md5 恢复 `2b1145c5` 零残留、health 200。
> - CI/O3：本地 `80c52d4`（tree `42a2642`）→ format-patch → O3 `bf6cf4c`（tree 同）→ push 远端 main `43c77f0..bf6cf4c`；O3 aarch64 `cargo build --release -p mystery-server` + `trunk build --release` 均 EXIT=0；server 完整继承 12 项 `MYSTERY_*` env 重启（PID 410437→416086，旧二进制备份 `/tmp/mystery-server-w256-backup`，新 md5 `101a3495…`），health 200；CI run `46785701581`（#49，commit `bf6cf4c`）**completed success**（GitHub API IP 限流，改用 Actions 列表页实时 JSON 解析状态）。
> - 产物：`/workspace/W257_个股详情加入自选失败修复_自测交付.md`。

> **W256（2026-12-02）· 所有表格表头支持排序 / 筛选 / 统计**：
> - 需求：用户要求「所有的表格表头都支持排序筛选统计」。排查前端 `mystery-web`（单文件 4291 行、30+ 处 `<table class="grid">`）仅扫描表 1 处有 Rust 排序筛选，其余全为静态表格、无任何表头交互；逐表改造需改 30+ View 且耦合各自响应式信号，易漏。故采用**通用客户端增强**方案。
> - 实现（`index.html` 注入 IIFE + `style.css` 追加样式，纯前端零 Rust 改动）：覆盖全部 `table.grid`（含 Leptos 动态渲染）——①**排序**：点击表头升/降切换，数值列按数值（识别 `,%↑↓`）、文本列按 `localeCompare('zh')`、空值恒末、稳定排序、▲▼ 标记；②**筛选**：表头 ▾ 按钮弹层，支持「包含/等于」+ 候选值 datalist + 清除本列/全部；③**统计**：底部自动统计行，数值列 Σ 求和并点击循环 `Σ→x̄→min→max→n`，标识列（代码/名称/状态/日期等关键词）显示 `非空 N / 唯一 N`。
> - 关键设计：`.th-sort` 原生排序扫描表只补统计行、不重复注入排序/筛选；`MutationObserver` + `__teEnhanced` 标记覆盖动态表且防 rescan 死循环；排序/统计均幂等写 DOM 防 observer 自激；样式全用主题变量（浅色/深色/跟随系统三态自适应）。
> - 自测：JS `node --check` 通过；Playwright 合成测试页 4 类表格（普通/原生排序/动态/标识列）全绿——评分升降序 `[42,75,90]`/`[90,75,42]`、统计 `Σ207`→`x̄69`、筛选「茅台」仅剩 1 行、代码列 `非空2` 不误求和、JS 错误 0；本地 `cargo check -p mystery-web --target wasm32-unknown-unknown` 通过。
> - **生产真实验证暴露 2 bug 并修复**（合成页浏览器自动补 tbody 未覆盖）：①Leptos `createElement` 建表 `<tr>` 直挂 `<table>` 无 `<tbody>`（`t.tBodies.length=0`），首版依赖 `t.tBodies[0]` 致动态表不增强 → 改 `t.rows` 统一遍历（本地 `d754129`/O3 `0be681b`）；②Leptos 异步填数据行时统计行已在空表阶段定格"非空 0"、且无 tbody 时 `appendChild` 把数据行移到统计行后 → observer 检测行数变化重算统计 + 排序改 `insertBefore(x,tFoot)`（本地 `3d1422c`/O3 `31ab3b8`）。修复后生产板块强度表 709 行复验：`enhanced=true`、7 可排序表头、统计行 `非空709/Σ8619.02/Σ3809.63/…`、排序首行 0.00、统计行恒末尾、JS 错误 0。
> - CI/O3：本地 `12b4b46`→`d754129`→`3d1422c`（tree `09f4abf`→`9d0f4b9`→`9142fc6`）经 format-patch 上传 O3 → `git am` → O3 `1712c4d`→`0be681b`→`31ab3b8` push 远端 main（本地/O3 tree 逐次一致）；CI run `46777455968`（主体 #47）与 `46779109005`（fix2）均 **completed success**（13 步骤全绿）；O3 aarch64 `trunk build --release` 3 次均 EXIT=0，服务 PID 410437 无需重启（纯静态资源实时读取）health 200。
> - 产物：`/workspace/W256_全表格表头排序筛选统计_自测交付.md`。

> **W255（2026-12-02）· 板块清单去除无 K 线板块 + scan_signals 原生化（阶段4第2批）**：
> - 背景：用户反馈「去除不能获取 K 线的板块」+「继续 Rust 重构」。排查：生产库 `sector_meta` 709 个启用板块中 20 个在 `sector_kline` 无 K 线（养殖业/化学制品/特钢等），但 `/api/sectors`、`/api/sector/search`、`/api/search/all` 仍返回它们 → 点击后无法分析详情。这 20 个板块是数据缺口（meta 先于 K 线入库），非 Rust 引入。
> - 板块过滤（数据层统一标志）：`data.rs::sectors()` SQL 增加 `CASE WHEN EXISTS(SELECT 1 FROM sector_kline k WHERE k.sector_code='ths_'||m.base_code) THEN 1 ELSE 0 END AS has_kline`；`sectors_handler`（清单）、`sector_search_handler`（首字母联想）、全局搜索板块分支统一过滤 `has_kline=0`。`sector_has_kline()` 对无该字段的旧数据保守放行。单测 `sector_kline_filter_tests::filters_no_kline_sectors` 覆盖 1/0/缺字段三态。
> - scan_signals 原生化（阶段4第2批，纯计算函数）：新增 `mystery_core::scan_signals`（`classify` / `three_resonance_of` / `filter_by_signal`），100% 对齐 Python `mystery/core/scan_signals.py`：vap_atr_break 读突破信号、chip_low=缩量(<2%)AND低位(平台门/回撤≥15%)、unknown 禁止当 True、chip_quiet 高位缩量、形态读 mystery.signal、阶段/突破质量读 mystery.stage、yearline_candidate 读 250 战法候选；Python `round(x,4)` 用自实现 half-even `py_round4` 对齐。金标脚本 `scripts/gen_scan_signals_gold.py` 生成 15 用例 + 9 信号过滤 + 三级共振，Rust 测试 `scan_signals_gold.rs` 递归逐字段对拍（浮点 1e-9 容差）2 项全绿。**当前为库能力就绪**：Rust server 扫描仍走 Python 桥接、信号字段从已落库 DB 读，待扫描编排器原生化后接入 `classify`。
> - 自测：`cargo test -p mystery-core --test scan_signals_gold` 2/2；`sector_kline_filter_tests` 1/1（server 44 项）；`cargo test --workspace` 全绿。
> - CI/O3：本地 commit `d0d0613` → format-patch 上传 O3 → O3 commit `10b11bb` push 远端 main（本地/O3 tree hash 均 `a98bd2f` 一致）；CI run `46768679123` **completed success**；O3 aarch64 `cargo build --release -p mystery-server` + `trunk build --release` 均 EXIT=0，重启服务（PID 410437）health 200；生产实测（Bearer token）：`/api/sectors?kind=industry` 由 321→**301**（has_kline 字段就位、无 has_kline=0 项），`/api/sector/search?q=养殖` 仅剩生猪/肉鸡/其他养殖（无 K 线的「养殖业」已滤除），`/api/search/all?q=养殖业` 板块结果同步过滤；无头浏览器验证板块清单显示 301、JS 错误 0。
> - 产物：`/workspace/W255_板块清单去除无K线板块与scan_signals原生化_自测交付.md`。

> **W254（2026-12-02）· 行业归属兜底 + 指数/板块研判详情补齐**：
> - 背景：用户反馈「行业趋势—板块: 未知（如中国船舶）、指数和板块依然无法分析详情」。排查：①生产库 `stock_sector_rel` 49356 条中仅 14 条 `is_primary=1`，原版 `get_industry` 查主行业返回 None → 个股详情恒显示"未知/行业趋势—"（数据侧历史缺回填，非 Rust 引入）；②Rust `/api/sector/analysis` 只返回轻量 `analyze_daily`，缺原版 `analyze_sector`（真实板块指数 K 线 + 强度分 + 吸筹 + 强相关个股）与 `analyze_index` 研判详情。
> - 行业兜底（原生 Rust）：新增 `native_sector::enrich(payload, sql)`——当 `payload.sector.行业名称` 空/未知时，从 `stock_sector_rel` 的 881（一级行业，优先）/884（细分行业）板块 + `sector_meta` 名实时解析主行业，用 `mystery_core::sector_strength::industry_score`（与原版同一函数、0~25/>12.5 向上）算行业趋势分回填 sector（标 `来源=native_fallback`）。不写生产库、零风险；挂到 `stock/full` 与 `stock/analyze-live` 快照/live 两条路径。
> - 研判详情（桥接原版，口径零偏差）：新增 `rust/scripts/market_detail_panel.py`（`sector`/`index` 子命令，直接调原版 `analyze_sector`/`analyze_index`）；后端 `AppState` 增 `market_detail_script` + env `MYSTERY_MARKET_DETAIL_SCRIPT`，新路由 `GET /api/market/detail?kind=index|sector&code=&name=`（白名单校验 + spawn_blocking）。前端 `StockFullView` 指数/板块查询并行拉研判详情，新增 `MarketDetailView`（年线位置/涨跌/均线/板块强度分/主力吸筹/日周K形态/强相关个股表），修复占位提示竞态；CSS 增 `.market-detail`。
> - 自测：`native_sector` 3 单测（881/884 识别+优先级、未知名判定、已知行业幂等跳过）；`cargo test --workspace` 全绿（server 43 项）；O3 生产 venv 实测 `market_detail_panel sector 881155.TI` 得 has_data=true/strength=11.48/8 强相关股、`index 000300.SH` 得年线-11.02%/疑似吸筹。
> - CI/O3：本地 commit `5f5dd94` + fix `e198c70` → format-patch 上传 O3 → O3 commit `4adf2b6` + `4f87a9e` push 远端 main（本地/O3 tree hash 均 `410c05c` 一致）；CI run `46694985570` **completed success**；O3 aarch64 `cargo build --release -p mystery-server` + `trunk build --release` 均 EXIT=0，重启服务（PID 399880）health 200；生产实测（Bearer token）：600150 sector 由「未知」→「军工装备/881166.TI/趋势分11.83/source=native_fallback」、`market/detail` 银行 has_data/strength11.48/8强相关股、沪深300 年线-11.02%/疑似吸筹；无头浏览器验证三类标的研判详情展示、空态提示消失、JS 错误 0。
> - 产物：`/workspace/W254_行业归属兜底与指数板块研判详情_自测交付.md`。

> **W253（2026-12-01）· 自选股可设置持仓 + 可修改子目录（补齐前端编辑入口）**：
> - 背景：用户反馈「自选股无法设置持仓，无法修改子目录」。排查：后端 `/api/watchlist/hold`（`native_watchlist::hold`）早已就绪，但前端分级页「持仓」列仅为只读 ✅/— 文本，无任何写入入口；子目录（board 数组）后端完全没有写能力，前端仅 W226 的筛选 chips，无编辑入口。
> - 后端：`native_watchlist.rs` 新增 `set_board(codes, boards, mode, bkdir)`——对齐原版 `board=List[str]` 语义，mode=add（追加去重）/remove（移出）/replace（替换给定集合，传空即清空）；仅改已存在自选股（不存在的代码跳过，避免误加自选）；复用 `write_items` 的 indent=1 + 写前备份 + mifav 触发。`run_watchlist` 注册 `board` 命令。`main.rs` 新增 `POST /api/watchlist/board`（`wl_board_handler`，write_guard + 代码/目录名白名单校验）。
> - 前端：`WatchlistTierView` 持仓列改为可点击按钮（☆设持仓 / ✅持仓，复用 `/api/watchlist/hold`）；表格下方新增「修改子目录到选中」区——目录名（多个用 、 分隔）+ 模式下拉（加入/移出/设为唯一）+ 应用按钮，复用 `/api/watchlist/board`。CSS 增 `.chip.held`/`.board-edit`。
> - 自测：`native_watchlist::tests::set_board_matches_original_semantics` 隔离临时 watchlist，验证 add 追加去重 / remove 移出 / replace 替换 / replace 空清空 / 缺失代码跳过 / 非法目录名（含逗号）拒绝，全绿；为消除与 `native_tdx` 测试的环境变量竞争，crate 根加 `#[cfg(test)] TEST_ENV_LOCK` 串行锁。`cargo check -p mystery-web --target wasm32` 通过；`cargo test --workspace` 全绿（server 40 项）。
> - CI/O3：本地 commit `436d548` → format-patch 上传 O3 → O3 commit `5e64fb9` push 远端 main（本地/O3 tree hash 均 `5d01194` 一致）；CI run `46685324732` **completed success**；O3 aarch64 `cargo build --release -p mystery-server` + `trunk build --release` 均 EXIT=0，重启服务（PID 396712）health 200；生产实测（鉴权 Bearer token）：items 返回 257 只含完整 board、board add/replace 写闭环落库并恢复、hold on/off 写闭环落库并恢复，零残留。
> - 产物：`/workspace/W253_自选股持仓设置与子目录修改_自测交付.md`。

> **W252（2026-12-01）· 个股分析整合（完整8区实时 + 加自选 + 消除"必须全量扫描"依赖）**：
> - 背景：用户反馈四问题——①个股分析内容不全面（仅 `/api/analysis` 3 块）②不支持加自选 ③完整明细必须跑全量扫描（走 `latest_payload` 快照）④个股完整明细与个股分析两页分离。
> - 后端：新增 `GET /api/stock/analyze-live`（`main.rs::stock_analyze_live_handler`）——快照优先（`source=snapshot`），未命中则经 `rust/scripts/analyze_live_panel.py` 调用生产 venv 原版 `mystery.services.analyze.analyze_one_stock` 实时算完整 8 区 payload（`source=live`，口径零偏差），再挂 `native_accum::enrich`。AppState 增 `analyze_live_script` + env `MYSTERY_ANALYZE_LIVE_SCRIPT`。
> - 前端：`Tab::Stock`/`Tab::StockDetail` 合并渲染增强版 `StockFullView`（完整 8 区 + 实时分析 + 财务/分钟MACD + 板块分析 + 评论）；个股查询改走 `/api/stock/analyze-live`；详情页加"☆加入自选/⭐已自选·点击移出"（复用 `/api/watchlist/add|remove`）；侧栏移除重复"个股完整明细"项；保留 `?stock=CODE` 与扫描表详情直达兼容。
> - 自测：`cargo check -p mystery-server` / `-p mystery-web --target wasm32` 通过；全套 workspace **87 项全绿**；O3 生产 venv 实测 `analyze_one_stock` 2.84s、桥接脚本 `000690.SZ` 得 21 顶层字段/9 mystery/2 chan/含 accumulation。
> - CI/O3：本地 commit `e3a613d` → format-patch 上传 O3 → O3 commit `e8df586` push 远端 main；CI run `46675199363` **completed success**；O3 aarch64 `cargo build --release -p mystery-server` + trunk web wasm 均 EXIT=0，重启服务（PID 393414）health ok；端到端实测：未扫北交所 `bj.920000` 走 `source=live` 实时出完整 payload、已扫 `600519.SH` 走 `source=snapshot`；无头浏览器验证侧栏"个股完整明细"已移除、8 区展示、"☆加入自选/⭐已自选"按钮状态切换正确。远端 main `e8df586`（本地 `e3a613d` 内容一致、树 hash `c1ca31d` 相同）。
> - 已知限制：北交所 `920000.BJ` 经 `native_watchlist::normalize_symbol` 转 `bj.920000` 后 CLI 不识别，加自选返回 ok 但不落库（既有边界问题，非 W252 引入；沪深代码正常）。
> - 产物：`/workspace/W252_个股分析整合_完整8区实时与自选与消除扫描依赖_自测交付.md`。

> **W251（2026-12-01）· scan_market 阶段4（第1批）：高信噪比形态检测原生化**：
> - 定位：阶段3 纯计算模块已全原生，但运行时仍走 Python 编排。阶段4 目标落地 Rust 版 `run_mystery`→`analyze_one_stock` 全字段编排器（payload 40+ 字段），本批先迁依赖最少、纯 K 线、有明确生产调用点的 `patterns_adv` 三函数。
> - 移植：Python `mystery/core/patterns_adv.py` 的 `detect_bullish_engulfing`（强势反包阳：昨阴今阳+吞没+放量>1.5×+强势位置）、`detect_gap`（向上跳空三类突破/持续/衰竭+1%幅度闸门+三日不补）、`detect_low_ground_volume`（低位地量：回撤≥15%+近20日地量+MA20<MA60），迁到 Rust `mystery-core::patterns_adv`（纯计算零 IO、零新增依赖），`lib.rs` 注册。附 `Bar` + `bars_from_json`（直接吃裸K，无需 enrich）。三函数被 `run_mystery` 挂入 `bd.signal`/`bd.patterns`。
> - 对齐要点：round half-even 用 `format!("{:.*}").parse()`；f-string float 默认 str（`{GAP_MIN_PCT}`→`1.0`）用 `py_float_str` 补 `.0`，`{:.2f}/{:.1f}`→`{:.2}/{:.1}`；常量 VOL_RATIO=1.5/LOW_RETRACE=0.15/CONSOLIDATION_RANGE=0.12/RALLY_PCT=0.35/EXHAUST_GAP_PCT=3.0/GAP_MIN_PCT=1.0/FILL_CONFIRM_DAYS=3/GAP_EPS=1e-6；缺口幅度闸门仅「最近一次」跳空计入选「不回溯历史」（W41 口径）；三日不补 low 连续 > 昨高计数。
> - 金标：`scripts/gen_patterns_adv_gold.py` 从 `w241_gold.json` 真实 3 股（1200根）+ 6 合成（强势反包阳/突破缺口/噪声缺口<1%/低位地量/数据不足2/3/50根）产出；`tests/fixtures/patterns_adv_gold.json`（573KB）。
> - 自测：`tests/patterns_adv_gold.rs` 递归逐字段 diff=0（浮点 1e-6 容差、键集合严格），**全绿**（真实3股+6合成覆盖各分支）。
> - 本轮仅 core 新增模块未接 handler，运行时行为不变。阶段4 剩余：resonance 辅助/三振/综合信号/patterns四检测器/build_technical_snapshot/突破质量/scorer.combine/全字段编排 + 数据层 amount + 主扫描CLI/sector_scan/rebuild 去 Python。
> - CI/O3：本地 commit `ccccb60` → format-patch 上传 O3 → O3 commit `872c57d` push 远端 main；CI run `46665289618` #42 build-and-test **succeeded in 8m41s**（1 warning，非失败）；O3 aarch64 `cargo check -p mystery-core` EXIT=0 + 对拍 1/1 全绿。远端 main `872c57d`（本地 `ccccb60` 内容一致、树 hash `b6fd46` 相同，hash 因提交者不同而异）。本轮仅 core 新增模块，binary 行为不变，O3 服务未重启。
> - 产物：`/workspace/W251_scan_market阶段4第1批_高信噪比形态检测原生化_自测交付.md`。

> **W250（2026-12-01）· scan_market 阶段3（第5批，收尾）：平台突破 + 多周期箱体原生化**：
> - 移植：Python `mystery/core/mystery_rules.py` 的 `_analyze_cycle_box`（周/月箱体：上沿/下沿/当前价/位置5态/状态5态/距上下沿/自适应周期/详情）+ `platform_breakthrough_analysis`（主入口：自适应 VAP-ATR 平台 + 周/月箱体 + 固定 20 日箱体 + 突破/买横信号），迁到 Rust `mystery-core::platform_breakthrough`（纯计算零 IO、零新增依赖），`lib.rs` 注册。自适应平台复用 `display::analyze_platform`（已与 Python `analyze_adaptive_platform` 逐字段对拍），本模块组装成 Python dict 结构。
> - 对齐要点：嵌套 Option（`Vec<Option<f64>>::last().copied()` 须 `.flatten()`，debug 暴露）；round half-even 用 `format!("{:.*}").parse()`；pandas skipna（max/min/mean 跳 NaN、tail(n)）；f-string 文本 `{:.2f}/{:.1f}` → `{:.2}/{:.1}`、float 默认 str 补 `.0`；涨跌停 300/301/688→20% 其余 10%；箱体 tolerance=0.02 五态判定顺序逐字复刻。
> - 金标：`scripts/gen_platform_breakthrough_gold.py` 从 `w241_gold.json` 真实 3 股日K（1200根）复用生产 `enrich_indicators` 产出指标列，周/月线 `resample("W-FRI"/"ME")` 派生（同 `analyze.py::resample_bars`）；真实 3 股 + 无周期 + 合成横盘买横 + 放量突破 + 数据不足 30 日；`tests/fixtures/platform_breakthrough_gold.json`（1.15MB）。
> - 自测：`tests/platform_breakthrough_gold.rs` 递归逐字段 diff=0（浮点 1e-6 容差、键集合严格），**2/2 全绿**。覆盖横盘整理/买横机会/无周期/数据不足等分支。
> - 本轮仅 core 新增模块未接 handler，运行时行为不变。**阶段3 纯计算模块至此全部原生化**（candlestick/wave3/yearline_wave/mystery_rules 主升浪/平台突破+多周期箱体）。
> - 剩余（阶段4+）：service 外壳/payload 全字段编排器（Rust 版 run_mystery→analyze_one_stock 40+ 字段）、`data.rs::daily_bars` 补 amount、主扫描 CLI/sector_scan/rebuild 编排层去 Python。
> - CI/O3：本地 commit `2fd86ba` → format-patch 上传 O3 → O3 commit `a0765f2` push 远端 main；CI run `46638973989` 13 步骤全 success（Test core / Build server / Install trunk / Build web wasm / Package 全绿）；O3 aarch64 `cargo check -p mystery-core` EXIT=0 + 对拍 2/2 全绿。远端 main `a0765f2`（本地 `2fd86ba` 内容一致、hash 因提交者不同而异）。本轮仅 core 新增模块，binary 行为不变，O3 服务未重启。
> - 产物：`/workspace/W250_scan_market阶段3收尾_平台突破与多周期箱体原生化_自测交付.md`。

> **W249（2026-12-01）· 三项生产问题修复（MACD 死叉误显示 / 台账链接 / 登录鉴权）**：
> - **① MACD 30m 死叉误显示金叉（宝新能源 000690）**：根因是 W184 粘合死区连锁 bug——15:00 收盘后 DIF=0.0621<DEA=0.0657（真实死叉），差值 0.0036 落死区 → `state="粘合"` → `minute_macd.detect_crosses` 的 `if cur not in (金叉,死叉): continue` 跳过写 `macd_state` → 表里残留上午 11:31 旧金叉（0.074>0.0622）→ 报告 `_minute_macd_of` 读表误显示金叉。修复三层：`mystery/core/macd.py` 增 `raw_state`（真实 DIF/DEA 方向，不受死区影响）+ `summarize` 带出；`detect_crosses` 每轮都写表（写 raw_state，粘合只抑制通知，保留 W184 意图）；`analyze._minute_macd_of` 加 `_refresh_macid_if_stale`（状态 ts 落后于最新已收盘 K 线时按需重算，展示层自愈）；`scan._backfill_macd_from_state` 扩展为对老 job 已有但陈旧的 macd 也按 K 线刷新（且不覆盖刷新值）。O3 生产实测：`_minute_macd_of(000690)` 与 `scan_results_of(13)` 30m 均从旧金叉自愈为**死叉**（dif 0.0621/dea 0.0657/ts 15:00），60m 保持金叉；job13 一次性刷新 97/251 票陈旧快照。测试 `tests/test_w249_macd_stale_state.py` 8 项 + W184 8 项全绿。
> - **② 扫描任务台账详情/Excel 链接缺失**：统一台账表的「后台编排」行即使带 `job_id` 也未生成详情/Excel 链接（Excel 列和操作列恒「—」）。`mystery-web/main.rs::TaskPanel` 编排行改为按 `job_id` 匹配 `/api/scan/reports` 报告文件生成 Excel 下载链接 + 完成态「详情↗」新标签跳转（与历史扫描 job 行一致）。无头浏览器实测台账 28 行、详情按钮 7、Excel 链接 3。
> - **③ 网站登录无鉴权**：Rust Web 完全无鉴权（原版 Python 有 PBKDF2+token+cookie）。新增 `mystery-server/src/auth.rs`：复用生产凭据 `~/.config/czsc_mi/web_auth.json`（PBKDF2-HMAC-SHA256/200000 次），`POST /api/auth/login` 校验密码并签发 HMAC token（`exp.nonce.hmac32`，密钥派生自凭据 hash，与 Python `make_auth_token` 互通）+ HttpOnly cookie（48h），`GET /api/auth/status` 查状态（`?at=` token 验过转写 cookie 供跨标签），middleware 保护所有 `/api/*`（白名单 health/auth/plotly），失败限速文件级 8 次锁 60s。凭据文件不存在时鉴权自动关闭（向后兼容）。前端 `mystery-web` 加 `AuthGate` 闸门（登录页 + 状态检查）与 CSS。Rust token 签名词对拍 Python（auth.rs 单测 4/4）。
> - 自测：Rust 全套 79 项全绿（W248 的 77 + auth 单测等）；O3 生产 venv 验证 000690 死叉自愈。
> - CI/O3：CI run `46631810203`（commit 2467088）**success**（6m42s）；O3 aarch64 release 编译 server+web wasm 成功并部署（新 PID）；生产实测鉴权 status required=true / 未登录 API 401 / health 200 白名单 / 错误密码 401，登录页无头浏览器渲染正常 JS 0 错误；job13 macd 快照刷新 97/251 票。远端 main `0a9eb8d`（含 doc/test 补记），本地/O3/远端一致。
> - 产物：`/workspace/W249_三项生产问题修复_MACD死叉台账链接与登录鉴权_自测交付.md`。

> **W248（2026-12-01）· scan_market 阶段3（第4批）：mystery_rules 主升浪展示规则原生化**：
> - 移植：Python `mystery/core/mystery_rules.py` 的 `main_bull_wave_analysis`（主升浪状态四态）+ `main_bull_wave_checklist`（主升浪 8 项），迁到 Rust `mystery-core::main_wave`（纯计算零 IO），`lib.rs` 注册。
> - 对齐要点：`round()` half-even 用 `format!("{:.*}").parse()`（平台范围 round(x,2) 逐位对齐）；pandas skipna（max/min/mean 跳 NaN、tail(n).dropna()、RSI 倒数第6项原始序列不 dropna、缺数显式标注不按0）；f-string `{:.2f}/{:.1f}` 文本逐字复刻。
> - 金标：`scripts/gen_main_wave_gold.py` 从 `w241_gold.json` 真实 3 股日K → `indicators.enrich_indicators` → `MysteryLogic` 两方法产出期望；含 2 合成（上涨突破/下跌缩量）+ 数据不足用例；`tests/fixtures/main_wave_gold.json`（1.05MB）。
> - 自测：`tests/main_wave_gold.rs` 递归逐字段 diff=0（浮点 1e-6 容差、键集合严格），**3/3 全绿**。
> - 附带修复（真实 bug）：全套 debug 测试暴露 `candlestick.rs` 无符号减法下溢——`i - n + 1` 按左结合为 `(i-n)+1`，`i==n-1` 时下溢 panic（release 不查溢出故此前未暴露）。3 处（`ma`/`avg_body`/`p_diedie_duofangpao`）统一改先加后减 `(i+1)-n`，candlestick_gold 2/2 恢复。
> - 本轮仅 core 新增模块未接 handler，运行时行为不变。阶段3 剩余 `platform_breakthrough_analysis`/`_analyze_cycle_box`（多周期箱体，随 service 外壳阶段处理）。
> - CI/O3：本地 commit `9c664f5` → patch 上传 O3 → O3 commit `147eec6` push 远端 main；CI run `46616549891` 13 步骤全 success（Test core / Build server / Build web wasm / Package 全绿）；O3 aarch64 对拍 3/3 全绿。
> - 产物：`/workspace/W248_scan_market阶段3_mystery_rules主升浪展示规则原生化_自测交付.md`。

> **W247（2026-12-01）· 个股完整明细统一查询 + 板块分析 + 深色模式（前端 UI 增强）**：
> - 统一查询：`mystery-web::StockFullView` 输入框改为 `/api/search/all` 联想（个股/指数/板块 + 名称/代码/首字母），按 kind 分流：个股走 `/api/stock/full` 扫描快照 8 区 + 板块分析，指数/板块走 `/api/analysis`/`/api/sector/analysis` 实时技术分析（复用 `AnalysisView`）。手动输名称先经 search 解析代码。
> - 板块分析：个股明细新增"板块分析"details，行业名称 → `/api/sectors` 拿 sector_code → `/api/sector/analysis` 技术研判。
> - detect_kind 提取全局并修正：原把 6 位数字 base 全当板块（`600312.SH` 误判 422），现板块须 `.TI` 后缀或 `881/884` 段。
> - 深色模式：`style.css` 全量 CSS 变量化（~40 变量），`[data-theme=dark]` 覆盖；`App()` 加 ThemeMode 三态（浅色/深色/跟随系统），`<html data-theme>` + `localStorage["czsc_theme"]` 持久化 + `matchMedia(prefers-color-scheme)` 监听；顶栏加切换控件；web-sys 增 Storage/MediaQueryList 等 feature。
> - 自测：wasm check 通过；全套 **72 项全绿**；O3 trunk 构建 EXIT=0；无头浏览器验证主题三态+持久化+统一查询+个股快照+指数/板块分析全绿，JS 错误 0，深色截图目视通过。
> - 产物：`/workspace/W247_明细页统一查询与板块分析_深色模式_自测交付.md`。

> **W246（2026-12-01）· scan_market 阶段3（第3批）：yearline_wave 250 日线主升浪原生化**：
> - 移植：Python `mystery/core/yearline_wave.py`（701 行）逐字迁到 Rust `mystery-core::yearline_wave`（699 行），覆盖常量 + 工具 + 六要素（平/粘/翘/穿/踩/涨）+ 筛选风控 + `_stage`/`_last_cross`/`evaluate`/`compact`。六字诀、五阶段、三态结论、10 铁律、有效跌破止损齐备。纯规则零 IO，`lib.rs` 注册。
> - 对齐要点：`round()` correctly-rounded half-even（`round(x,0)` 返回浮点）；`_p` 稀疏覆盖 DEFAULTS；`CLUSTER_MAS` 排序去重；f-string 数值文本（{:+.2f}/{:.2f}/% 格式）逐字复刻；compact 取 `checks[name].ok`。
> - 金标：`scripts/gen_yearline_wave_gold.py` 从 `w241_gold.json` 三股真实日K生成；真实 3 股 + 13 参数覆盖 + 6 合成（cross+cross_aux/pullback+resurge/gain/context）+ 数据不足 + compact。cross 分支经搜索尾段 `[9.0,9.1,9.3,9.6,15.0]` 精确触发。
> - 自测：全部用例逐字段对拍 **diff=0**（5/5 测试）；全套 workspace **72 项全绿**（较 W245 的 65 项 +7，0 失败）。
> - 本轮仅 core 新增模块未接 handler，运行时行为不变。阶段3 剩余 mystery_rules + service 外壳。
> - 产物：`/workspace/W246_scan_market阶段3_yearline_wave主升浪原生化_自测交付.md`。

> **W245（2026-12-01）· scan_market 阶段3（第2批）：wave3 三浪主升策略原生化**：
> - 移植：Python `mystery/core/wave3.py`（886 行）逐字迁到 Rust `mystery-core::wave3`（870 行），10 个纯函数全覆盖（assess_positions/detect_wave_structure/iron_rules/workflow/position_size/pearson/correlation_matrix/portfolio_risk/evaluate/evaluate_portfolio）。三态 verdict（候选/观察/回避）、九铁律、十步流程、组合相关风险齐备。纯规则零 IO，`lib.rs` 注册。
> - 对齐要点：`round()` correctly-rounded half-even；`min/max(range,key)` tie 取首次出现；组合 items 保序；note 文本 total_risk_pct 三位小数逐字对齐。
> - 金标：`scripts/gen_wave3_gold.py` 从 `w241_gold.json` 三股真实日K + pandas W-FRI/ME 重采样周/月K生成；合成用例覆盖数据不足/第三浪突破候选(7/7)/无W1/W2过深 + 仓位边界5例 + pearson 3例 + 组合层3候选高相关。
> - 自测：真实股票 + 合成 + 边界 + 组合逐字段对拍 **diff=0**；新模块单测 2/2；全套 workspace **65 项全绿**（0 失败）。
> - 本轮仅 core 新增模块未接 handler，运行时行为不变。阶段3 剩余 yearline_wave/mystery_rules + service 外壳。
> - 产物：`/workspace/W245_scan_market阶段3_wave3三浪主升原生化_自测交付.md`。

> **W244（2026-12-01）· scan_market 阶段3（第1批）：candlestick 典型 K 线组合形态识别原生化**：
> - 移植：Python `mystery/core/candlestick_patterns.py`（674 行）逐字迁到 Rust `mystery-core::candlestick`，14 个检测器全覆盖（多方炮/仙人指路/早晨之星/黄昏之星/红三兵/三只乌鸦/锤头线/射击之星/看涨吞没/看跌吞没 + W83 四变体）。注册表/`resolve_enabled`/`format_summary`/`format_focus`/`detect_combo_patterns` 生产主入口齐备。纯计算零 IO，`lib.rs` 注册。
> - 对齐要点：Python `round()` 用 `format!("{:.*}").parse()` 实现 correctly-rounded half-even；detail 内 int/float 分别产出；hits 每形态保留最近 per 个 + 日期降序 + 跨形态二次排序逐字复刻。
> - 金标：`scripts/gen_candlestick_gold.py` 从 `w241_gold.json` 三股 1200 根日K生成，验证「完整1200根 vs 截断120根」结果一致（fixture 546KB→215KB）；14 合成用例覆盖全部检测器。
> - 自测：真实日K/周K 3 股 + 14 合成用例逐字段对拍 **diff=0**；新模块单测 2/2；全套 workspace **59 项全绿**（0 失败）。
> - 本轮仅 core 新增模块未接 handler，运行时行为不变。阶段3 剩余 wave3/yearline_wave/mystery_rules 展示规则 + service 外壳。
> - 产物：`/workspace/W244_scan_market阶段3_candlestick形态识别原生化_自测交付.md`。

> **W243（2026-12-01）· scan_market 阶段2：资金腿口径澄清 + 评分编排入口 native_analyze**：
> - 口径澄清（推翻 W241 已知边界）：W241 记的 300436 res 差5（Rust33 vs 历史金标28）实为**数据时点漂移**非算法问题。三次验证：① Python `analyze_capital_flow` 资金分档 12/8/5/3 与 Rust 逐档一致；② O3 现跑三股资金分 20/8/17 = Rust；③ Python `analyze_one_stock` 现跑 res=75/33/42，300436=33=Rust，历史金标 28 是 job#12 时点 amount 含 0 脏值的快照。
> - 基线修正：`w241_gold.json` 的 300436 res 28→33（现跑口径）；W241 测试取消否决路径 res 豁免，三股 score/res/year/mw 全严格断言 diff=0。
> - 生产入口：新增 `mystery-core/src/native_analyze.rs`（`DailyBar`/`IndexSeries`/`AnalyzeInput` + `production_score_options()` + `resample_weekly_last()` + `analyze_bars()`），把散落测试的"裸K线→评分结果"编排固化为可复用纯函数 API（评分层骨架，零 I/O）；`lib.rs` 注册。新增 `tests/w242_native_analyze.rs` 验证入口三股全对齐。
> - 自测：新模块单测 2/2、W241 全严格对拍 diff=0、生产入口对拍 diff=0、W197 1/1、全套 workspace **55 项全绿**。
> - CI/O3：提交 `70422cc`（未 skip ci）经 O3 deploy key 推送，CI run `46533607910` 全绿；O3 aarch64 编译 EXIT=0 + 两套对拍 EXIT=0（三股全 diff=0）；本轮仅 core 新增模块未接 handler，binary 行为不变、服务 PID 353000 未重启、本地/公网 health 200。
> - 已识别数据层缺口（阶段5接入时须解决）：`data.rs::daily_bars` 不含 amount（资金腿额比+5 依赖），需新增含 amount 的读取方法且不动现有端点列结构。
> - 产物：`/workspace/W243_scan_market阶段2_资金腿口径澄清与评分编排入口_自测交付.md`。

> **W242（2026-11-30）· 全市场扫描 UI 精简：Excel 下载入口下沉台账 + 两表合并 + 不自动加载详情**：
> - 需求：删除「全市场扫描」页顶部的「📥 Excel 报告下载」独立区块；改为在「扫描任务台账」列表每行内嵌 Excel 下载链接；「全市场扫描」进入时不自动加载首个 job 详情；「后台任务编排」与「扫描任务台账（详情单独打开）」两表合并为一张统一台账。
> - 改动（均在 `mystery-web/src/main.rs`）：① `ScanView` 删除 `reports` signal + `/api/scan/reports` 加载 + `report-bar` 区块（~30 行）；② `load_jobs` 去掉自动选中首个 job 并 `load_table` 的逻辑——只列任务入口，详情走台账单独打开；③ `TaskPanel` 新增 `reports` signal（随 load_tasks 轮询加载），把原「后台编排」表（7 列）与「扫描台账」表（9 列）合并为一张 10 列统一表：来源列区分「编排/扫描」，扫描 job 行按 `job_id` 匹配报告生成 `report-link` 下载链接（与详情页同源 `/reports/` 直链），操作列保留「详情↗」新标签打开。
> - 自测：`cargo check -p mystery-web --target wasm32-unknown-unknown` 通过（修复 1 处 Leptos 宏内全角标点须入引号的编译错误）；全套 workspace 测试无回归；CI + O3 部署验证见交付文档。
> - 产物：`/workspace/W242_全市场扫描UI精简_Excel下载下沉台账与两表合并_自测交付.md`。

> **W241（2026-11-30）· scan_market 计算内核原生化 —— 阶段1：W100 放量突破大盘腿 + 金标基线**：
> - 定性：全量迁移唯一剩余计算内核，分阶段推进。Rust 侧 `scan_table.rs` 只消费 Python 写的 `payload_json` 派生 66 列，无生成能力；总目标是落地 `analyze_one_stock` 的 Rust 等价物（40+ 字段 payload）。
> - 根因定位（三次验证收敛）：可行性验证发现完整路径 600312 score 差 15（46 vs 61）→ 排除数据源假设（Python 现跑 fetch_index 与 Rust 读同源）→ 锁定真实差异：金标 `共振口径.market_mode=volume_break`（W100 生产默认，放量倍增1.2/阈值80/高位off），而 Rust `analyze_market_trend` 只实现旧 MA 口径、硬编码 85/hard。
> - 修复：`scoring.rs` 新增 `analyze_market_trend_volume_break`（三条件：收盘涨+量≥前5均量×ratio+量>前5均量）+ `ScoreOptions`/`evaluate_with_options`（口径选项）；原 `evaluate` 保留，W197 零回归。
> - 对拍：`tests/w241_volume_break.rs` 三股——完整路径 600312 score **46→61 精确复现**（res=75/trend=向上），920839 score=0/res=42 对齐，300436 score=0（res 差5 为否决路径资金腿边界、不进 score）；W197 1/1 仍绿。
> - CI/O3：提交 `43f303a`（未 skip ci）经 O3 deploy key 推送，CI run `46429639633` 全绿；O3 aarch64 编译 EXIT=0 + 对拍测试通过，原 30 项 env 重启（PID 347452→353000），本地/公网 health 200 + 根路径 200。本轮改动仅 core 新增函数未接 handler，部署不改变运行时行为。
> - 产物：`/workspace/W241_scan_market内核原生化_阶段1放量突破大盘腿_自测交付.md`、金标 `/workspace/w241_gold_*.json`（3 股日K+带量指数+财务+payload）。后续阶段 2~6（规则移植/payload 编排/scan 编排/去 fork）按已拍板"彻底原生"继续。

> **W240（2026-11-30）· 自选股 3 子命令原生化（去 Python 桥接）+ 逐字段对拍**：
> - 新增 `mystery-server/src/native_tdx.rs`（~560 行）：.blk 解析（GBK/UTF-8/latin-1 回退、7位/6位代码、去重保序）+ 板块名映射（blocknew.cfg NUL 对/blockname.txt/board_display_overrides.json/zxg特例）+ `sync-boards`/`import-tdx`/`refresh-board-names` 原生实现。依赖 `encoding_rs`（lock 仅 +1 行）；股票名走已有 SqlClient::exec_blocking best-effort。
> - 接法：仅改 `native_watchlist::run_watchlist` 分派 + main.rs 注册 `mod native_tdx`；所有 handler 零改动，`run_watchlist_script` 自动走原生。至此 7 个 Python 桥接脚本全部无 server 调用方。
> - 对拍中发现并修复 2 处口径 bug：① 快照误用返回值 `{file,n}` 应为 `{file,codes}`（否则 refresh 读不到）；② W233 遗留空文件差异——tdx 三命令入口加 `ensure_watchlist()` 初始化默认 6 只，dry-run added 与原版一致。
> - 自测：server 全套 35/35（新增 4 个 tdx 测试），并发 3 次稳定；与原版 Python 逐字段对拍——sync-boards 的 watchlist.json 逐字段一致 + tdx_boards.json 逻辑一致、import-tdx 的 watchlist 逐字段一致（imported=1/skipped=2）。
> - 产物：`/workspace/W240_自选股3子命令原生化_自测交付.md`。

> **W239（2026-11-30）· CI 全绿 + O3 升级到纯 Rust 全原生 + 缠论图 symbol 格式修复**：
> - **CI 全绿验证**：W238 修复的 taiki-e/install-action@trunk 生效——run `46387940857` 13 步骤全 success，trunk 安装从 10+min 源码编译降为数秒；artifact `czsc-mi-rust` 产出（x86_64，O3 aarch64 不复用）。
> - **O3 升级部署**：从 `rust_main@7e5b3b7`（W233）升到 `main@bb5778c`（W236+W237+W238）。O3 无 PATH cargo 但有隐藏 aarch64 工具链 `/home/ubuntu/.cargo/bin`（1.100.1）+ trunk；备份旧 binary/dist 后本地编译 server（11m48s）+ web wasm，原 30 项 env 重启（PID 332468→344834）。
> - **发现并修复真实 bug**：缠论图 `chan_image_handler` 用内部格式 `000001.SZ` 查库，但 O3 生产库 code 是 `sz.000001` 小写前缀 → 404（W236 切原生丢失格式转换，本地合成数据单测未暴露）。加 `data::db_code_of(&sym)` 转换（与 stock/detail 口径一致），新增单测 `chan_symbol_to_db_code`（000001.SZ→sz.000001 等 5 断言），O3 实机单测 1/1 + 重编译通过后重启。
> - **验证**：缠论图 `000001.SZ` 200/239KB（11 类 trace 齐全）、周线 600519.SH 200、观测 check 508 规则原生求值 200、health/根路径 200；公网端到端全 200（0.5s）；无头浏览器 WASM 挂载、13 项侧边导航、JS 错误 0。
> - 产物：`/workspace/W239_CI全绿与O3升级部署_缠论图symbol格式修复_自测交付.md`、截图 `W239_O3纯Rust升级后首页.png`。

> **W238（2026-11-30）· CI 构建 trunk 安装提速**：
> - 诊断：W236/W237 两次 CI run（`46384486014`/`46386141926`）均卡在 `Install trunk`；jobs API 确认 core test、server build 已过，其余 pending。根因 `cargo install trunk` 源码编译 trunk 全依赖树，冷缓存 10+ 分钟逼近超时。
> - 修复：`.github/workflows/rust-build.yml` 改用 `uses: taiki-e/install-action@trunk`（ref 已验证 sha `8851a7cb`，拉官方预编译二进制 v0.22.2，数秒完成、零编译），其余步骤不变。
> - 验证：ref/资产元信息经 GitHub API 确认；本地下载受沙箱网络所限超时（非 URL 问题），CI 端到端待本次 push 触发新 run 验证。产物：`/workspace/W238_CI构建trunk安装提速_自测交付.md`。

> **W237（2026-11-30）· 观测条件手动检测原生化（去 Python fork）**：
> - 新增 `mystery-core/src/watch_eval.rs`：移植 `watch_engine.py`（179 行纯函数）ma/macd/bias + AND/OR 求值，口径对齐（MACD 复用 mystery_core::macd 同源、ma 金叉/死叉 n2 缺省 233、bias 阈值）。单测 3/3。
> - 新增 `mystery-server/src/native_watch_check.rs`：移植 `watch_service.evaluate_all`（285 行）读启用规则→逐标的取各周期收盘→watch_eval 求值→命中写库（mark_rule_hit 口径）→飞书 watch 渠道通知（curl 子进程零依赖）。`wr_check_handler` 切原生，删 watch_rules_panel.py check 桥接。
> - 全量单测：core 13/13 + server 30/30 通过。产物：`/workspace/W237_观测检测原生化_自测交付.md`。

> **W236（2026-11-30）· 缠论图原生化 + 分支归一 + CI 构建**：
> - **缠论图去 Python fork**：接入 czsc 1.0.2 Rust crate（`czsc-core`，MIT，与生产 venv `_native.abi3.so` 同源），新增 `mystery-core/src/chan.rs`（CZSC→FX/BI/ZS 封装）、`mystery-server/src/chan_plot.rs`（13 trace plotly Figure 原生构造 + 日/周/月重采样 + czsc MACD 口径柱×2）。`chan_image_handler` 改走原生，原 `gen_chan_html` 的 Python fork 删除。单测 3/3 通过（chan 2 + plot 1）；HTML 渲染口径对齐金标（K线/MA6/分型/笔/中枢/量/MACD），数值用普通 JSON 数组替代 plotly binary bdata（渲染等价）。
> - **分支归一**：`rust_main` 合并入 `main`（merge commit `1554e19`），后续仅基于 `main` 开发。
> - **CI 构建**：仓库改 public，恢复 `.github/workflows/rust-build.yml`（push main + workflow_dispatch 触发），GitHub Actions 自动 test/build/package 并上传 artifact。
> - 产物：`/workspace/W236_缠论图原生化与CI构建_自测交付.md`。

> **docs 归档登记（2026-11-30，全量）**：本设计文档第十四~十八章登记的历史产物 + 本章 Rust 重构 W195–W233（38 份）+ 规矩元文档 W205，共 **190 份**，已统一复制入库至 `docs/` 目录（与 `/workspace` 原件逐字节一致，排除无关文件 `道德经_...md`）。全文档产物索引中的 `/workspace/Wxxx.md` 均可在 `docs/Wxxx.md` 找到对应归档副本。

#### W233 · 7 个 Python 桥接脚本原生化（数据层 6 块去桥接，计算内核 scan_market 保留）
- 产物：`/workspace/W233_桥接脚本原生Rust重构_自测交付.md`
- 背景：用户指出 W228 架构澄清里「6 个 `*_panel.py` 桥接脚本复用原版 MysteryDB/analyze 逻辑」，质疑为何未重构成 Rust。用户拍板「全部 7 块原生 Rust 重写」。
- 关键架构发现：SQL-over-HTTP 网关（`sql_server.py:18610`）的 `execute/executemany/executescript` **本身支持写**（带 commit），Rust `data.rs::query()` 已在用它写台账。故数据层无需改网关。所有桥接都只经单个 `run_*_script(st,args)` 或内联 Command 调用——只需替换这些函数体，handler 与前端零改动，风险最低。
- 已完成原生化（6 块，均逐字段对比原版零偏差 + CRUD 闭环自测）：
  1. **评论 CRUD**（`native_data.rs`）：4 SQL + 表级 JSON 备份，list/add/update/delete 闭环全绿。
  2. **观测规则 CRUD**（`native_data.rs`）：三表事务 + 动态作用域解析（ALL_WATCHLIST/BOARD_DIR），list 全字段与原版一致、add/update/delete/resolve 闭环全绿；`check`（evaluate_all 计算+飞书）保留桥接。
  3. **配置覆盖层**（`native_config.rs` + `cfg_meta.json` 元数据单一来源）：6 组 fields/defaults/display 全字段与原版逐字一致；save 原子写（.tmp+replace）+ reset，Rust 保存后原版脚本读同文件热生效一致。
  4. **自选股管理核心**（`native_watchlist.rs`）：overview/add/remove/hold/export(5 种)/import，5 种导出**逐字节一致**；复刻 mifav_autosync 触发（指纹+state+后台 mifav-sync 命令），实测 add 后 git commit+push 与原版一致。sync-boards/import-tdx/refresh-board-names（依赖 fuyao HTTP/本地 blk）保留桥接。
  5. **报告上下文**（`native_report.rs`，新增 calamine 0.39 依赖）：纯 Rust 读生产 Excel 三 sheet，indexes 8/sectors 6/related 48/diag 32 行与原版逐字段一致。
  6. **个股详情吸筹**（`native_accum.rs`）：移植 `accumulation_from_result` 纯函数（LOW_RETRACE/_grade/_LEVEL_CN/证据链/结论），3 只票逐字段一致。
- 唯一保留桥接：**板块扫描 `scan_market`**（`sector_scan_panel.py`）——1262 行 scan.py + 完整评分体系（信号/三浪/缠论/资金流），属业务计算内核而非数据访问层；Rust `mystery-core` 仅 1681 行局部指标/评分，无完整 scan_market 对应实现。强行 Rust 重写无法保证口径零偏差，故保留（性质与已消除的数据层桥接不同）。
- Rust 新增模块：`native_data.rs` / `native_config.rs` / `native_watchlist.rs` / `native_report.rs` / `native_accum.rs` + `cfg_meta.json`；`data.rs` 加 `lastrowid` + `exec_blocking`。
- 自测：16 项 API 回归全通过（search 参数名误用 400 已用正确 `q` 复验 ok）、无头浏览器 3 路由 0 JS 错误、全量口径对比原版零偏差。
- 边界：所有数据层桥接脚本已不被 server 调用（保留文件仅作口径参照/回滚）；mi_fav 同步副作用按原版 best-effort 复刻。

#### W232 · O2/O3 MACD 金叉死叉报告不一致 —— 60m 配对相位残留根治
- 产物：`/workspace/W232_O2O3_MACD报告不一致_根因修复_自测交付.md`
- 背景：用户对比 11-30 10:01 两机飞书 MACD 变更报告，O3 5 条 / O2 3 条，60m 金叉死叉完全不同（O3 报天士力/中联重科/拓普集团，O2 报新希望），30m 却完全一致。
- 根因（三层，均已定位并证实）：
  1. **60m 配对相位残留（主因）**：`aggregate_60min` 按"每2根30m配对"，配对相位取决于 30m 起点奇偶。盘中 `sync_one` 只把聚合结果的 tail16 根写 60m，历史残留的旧相位 bar 位于窗口外永不覆盖 → 两机 60m 序列相位错位，DIF/DEA 系统性不同（如 601689 O2=0.2002/-0.5039 vs O3=0.03/-0.2933）。30m MACD 只依赖最近几十根 close、不依赖配对相位，故两机一致。
  2. **自选股不同源（次要）**：O2 `watchlist.json` 249 只、O3 253 只，O3 多 002157/002608/300824/600535/603087、O2 多 600690。天士力 600535 只在 O3 自选，故只 O3 报——属分实例配置差异，非数据错误，未强行同步。
  3. **收盘 rebuild 后盘中增量再污染**：15:35 `minute-macd rebuild` 本应全量重建，但盘中 tail16 写入持续引入新相位残留。
- 修复：
  - `mystery/services/minute_macd.py::sync_one`：60m 写入从 `tail60=bars60[-16:]` 改为**全量** `bars60`（upsert 幂等 INSERT OR REPLACE），每轮用当前统一相位覆盖全部 60m bar，根治相位残留。~250 行/票/轮，成本可接受。
  - `scripts/rebuild_60m_close.sh`：收盘 rebuild 后追加 `minute-macd rebuild-60m` 双保险。
  - 两机立即执行 `minute-macd rebuild-60m` + `sync` 修复当前库数据。
- 自测：
  - 修复前用当前 30m 统一重算 60m，两机 5 只共同持仓 DIF/DEA 完全一致（证明 30m 一致、仅 60m 库脏）。
  - 修复后两机按检测逻辑读库 60m：5 只 state 全部一致（000157/601689/600938/002820 金叉，000876 粘合），DIF/DEA 仅秒级微差。
  - 单测 O2 19 项 / O3 26 项通过；sync 两机成功（249/253 只，OK 247/251）。
  - 600535 差异定位为自选股不同源，非 bug，交付说明明确标注。


#### W231 · 扫描报告详情「板块分析页」缺失 + 报告内容空白 修复（Rust）
- 产物：`/workspace/W231_扫描报告详情板块分析页补齐_自测交付.md`
- 背景：用户反馈「对比扫描结果的详细报告，缺少了板块分析页，报告里很多内容也是空白的」。
- 根因：原版 `?scan_job=ID` 详情页在结果大表上方渲染三个只读分析区块——📊 各大指数研判 / 🏭 行业板块研判（含强相关个股）/ 🔍 六门闩诊断（W84/W85/W94），数据来自同一次扫描现算并原样落进生产 Excel 报告的三个 sheet。Rust `ScanDetailView` 只实现了结果表 + Excel 下载，三个分析区块整体缺失，用户看到的就只剩一张大片字段为空的个股表（指数研判列在个股行恒为「—」、MACD30/60 因 payload.macd={} 为空——这些原版 Excel 同样为空，属数据源缺失而非移植 bug）。
- 修复（零口径偏差：复用生产 Excel 三个 sheet，网页所见 = 下载报告所见）：
  - 新增 `rust/scripts/report_context_panel.py`：读该 job 最新 `扫描报告_job{id}_*.xlsx` 的「各大指数/行业板块/三振诊断」三 sheet，原样转 `{columns,rows}` JSON；行业板块 sheet 按股票代码正则拆出「强相关个股」明细区；0.3s 完成，不重算不改判。
  - Rust server：AppState 增 `report_context_script`；新增 `GET /api/scan/report-context?job_id=`，桥接脚本输出直接透传（无报告时 ok:false 优雅降级，前端不渲染区块）。
  - Rust web：`ScanDetailView` 在 Excel 下载与结果表之间新增「板块分析」区，三个 `<details>` 折叠区块（各大指数 / 行业板块+强相关个股 / 六门闩诊断），新增 `AnalysisSheetTable` + `sheet_parts` 只读渲染；`style.css` 加 `.report-analysis` 样式。
- 自测：API 返回 indexes 8 / sectors 6 / related 48 / diag 32 行，与 Excel sheet 行数逐一对齐；无头浏览器 `?scan_job=6` 八个 DOM 断言全过（含三个区块、48 条强相关个股明细、同源报告名），区块全展开截图数据填充正常；回归扫描表 66 列、Excel 直链 200/5.5MB、旧路由 301 保留 query、个股详情/系统状态 ok、无报告 job ok:false 降级；三开关 env 仍为空（W230 不被破坏）。


#### W230 · 形态分析总开关/混合分开关无法打开（env 钉死 + 网页无入口）修复
- 产物：`/workspace/W230_形态与混合分开关无法打开_修复自测交付.md`
- 根因：① O3 Rust 进程 env 钉死 `MYSTERY_CANDLE_ENABLED=0`/`MYSTERY_CHAN_ENABLED=0`/`MYSTERY_CHAN_SCORE=0`，而原版 `candle_options_effective()` 等明确「env 优先级 > 覆盖层文件」，网页保存 override 后仍被 env 覆盖 → 开关打不开；② 混合分开关在配置面板 5 组里根本没有入口，只在系统状态页只读展示；③ `~/.stockrc` 也 export 了 CHAN_ENABLED=1/CHAN_SCORE=0，`config.py` 导入时 setdefault 注入 os.environ，进一步压制覆盖层。
- 修复：
  - 原版 `runtime_settings.py` 新增 chan 覆盖层 helper（`CHAN_ENV_KEYS`/`CHAN_DEFAULTS`/`CHAN_OVERRIDE_PATH`/`chan_options_effective/display` 等），`analyze.py` 的 `chan_enabled()/chan_score_enabled()` 优先级改为 env > override 文件 > config.yaml。
  - `config_panel.py` 桥接脚本新增 `chan` 组（缠论结构展示开关 + 混合分开关），overview/save/reset 全链路支持。
  - Rust `mystery-server`：`valid_config_group` 放行 `chan`；系统状态页三处开关展示改为 `flag_effective()` 读 override+env 真实生效值（不再只看 env）。`mystery-web`：配置面板新增 chan 组。
  - O3 `.stockrc` 与 `mi_fav/o3/stockrc.env`：注释掉两行 CHAN env 固定（改由网页覆盖层控制）。
  - 干净 env 重启 mystery-server（不再 export 三个开关 env）。
  - `test_w38_stockrc.py` 断言从「env CHAN_ENABLED==1」改为「chan_enabled() 默认 true」，适配新设计。
- 自测：网页设 SCORE=0/1 → display=0/1、Python 实读 false/true、状态页「关（默认）」/「开」三处一致；形态开关键 0/1 → display 与 Python 实读一致；一键还原后回默认（chan开/混合分关/形态开）；32 个相关测试通过；公网 200。
#### W229 · 修复扫描报告详情跳转进首页 + Excel 下载入口不可见
- 产物：`/workspace/W229_扫描报告详情跳转与Excel下载修复_自测交付.md`
- 背景：用户反馈「扫描报告点击详情进的是首页不是详情页，也找不到 Excel 下载入口」。
- 根因：W228 切根路径后，前端仍残留 3 处硬编码 `/rust/?`（2 处扫描表「详情↗」跳个股明细、1 处台账「查看详情↗」跳扫描详情）；nginx 的 `location = /rust/ { return 301 /; }` 精确匹配优先，301 到 `/` 时**丢失 query string**（`?scan_job=6`/`?stock=xxx` 被丢弃），于是路由读不到参数停留在首页。Excel 下载入口本在详情页内，跳错页自然看不到（报告直链 `/reports/xxx.xlsx` 本身一直 200，5.5MB 正常）。
- 修复：
  - `mystery-web/src/main.rs`：3 处 `/rust/?` → `/?`（641/921/1097 行），详情链接直接走根路径，不依赖 nginx 跳转。
  - nginx `o3-czsc`：两条 `/rust/` 规则（精确+前缀）`return 301 /` → `return 301 /$is_args$args`，保留 query 作为旧书签兼容双保险。
  - 重新 `trunk build --release`（新 wasm hash），`nginx -t` PASS + reload。
- 自测：`/?scan_job=6` 200 且无头浏览器渲染「扫描任务详情（独立页）」+ 两份 Excel 入口（job6_20261127/28）+ 结果表数据；`/?stock=sh.600519` 200 显示个股完整明细；旧 `/rust/?scan_job=6` 301→`/?scan_job=6`（query 保留）；xlsx 直链 200/5.5MB。
#### W228 · O3 仅部署 Rust（下线 Streamlit / 根路径取代 /rust/）+ 全量数据重建
- 产物：`/workspace/W228_O3纯Rust部署_下线Streamlit_根路径_全量重建_自测与交付.md`
- 背景：用户要求「O3 部署纯 rust czsc_mi 服务，清理旧版本服务，网址取代 rust 后缀；全量重建数据」。
- 架构澄清：Rust Web（Leptos WASM + Axum）是用户入口，但其后端数据链路仍走 Python 内部服务——SQL 网关 `sql_server.py`（:18610）、`czsc-mi` CLI（扫描/重建/自选股）、6 个 `*_panel.py` 桥接脚本、共用主库 `mystery_cache.db`。这些是**内部数据层依赖**（绑定 127.0.0.1、不对外暴露），删除会导致全站失去数据；本次「清理旧版本」指下线对外的 **Streamlit Web 服务（:18601）**，保留内部数据服务。
- 实现：
  - **前端根路径构建**：`trunk build --release --dist dist`（不带 `--public-url /rust/`），index.html 资源改为 `/style-*.css`、`/mystery-web-*.js/wasm`，零 `/rust/` 残留。
  - **nginx 切流**：`/` 由 `proxy_pass 127.0.0.1:18601`（Streamlit）改为 `127.0.0.1:18620`（Rust）；删 `/rust/` 代理改为 `return 301 /`（兼容旧书签）；保留 `/api/`、`/reports/`。备份 `o3-czsc.bak-20261129-214300`，配置归档 `deploy/nginx/o3-rust-only.conf`。
  - **清理旧服务**：终止 Streamlit 进程（PPID=1、无 systemd/cron 自启，kill 后不复活），端口 18601 关闭。
  - **全量重建**：通过 `/api/rebuild/start` 串行触发 8 类 target（indexes/stocks/sectors/daily/weekly/monthly/min30/financial），CLI 侧写并发 guard 保证串行；编排脚本轮询 `bg_task_log` 终态，日志 `w228_full_rebuild_orchestrator.log`。
- 验证：`nginx -t` PASS；`/` 200 且标题为 Rust Web；根路径 wasm/css/js 200；`/rust/` 301→`/`；`/api/health` 200 write_enabled=true；Streamlit 进程清零、18601 关闭；全量重建 8 类终态与数据行数见交付文档。
#### W227 · 重建进度可视化 + 标的分析扩展（指数/板块）+ 缠论图提速
- 产物：`/workspace/W227_重建进度_标的分析扩展指数板块_缠论图提速_自测与交付.md`
- 背景：用户反馈「系统维护重建任务看不到进度 / 个股分析不支持大盘指数板块的分析 / 禅论结构图出来还是慢」。
- 实现（口径零偏差，复用原版计算/数据）：
  - **重建进度**：`DataOpsView` 加每 2 秒台账轮询（对齐 `SystemView` 3 秒机制），新增 `task_progress()` 进度条+百分比组件替换两处进度列。原版 CLI `rebuild --bg-task-id` 本就通过 `bg_task_log.log_progress` 实时写进度，前端缺刷新。
  - **标的分析扩展**：`StockView` 标题改「标的分析」，`detect_kind()` 识别个股/指数/板块；板块走 `/api/sector/analysis`、指数/个股走 `/api/analysis`（同一 `analyze_daily` 口径），`AnalysisView` 统一展示；个股保留财务详情块。新增 `GET /api/search/all` 三类统一联想（带 `kind` 标签）；抽 `major_index_names()` 常量共用。
  - **缠论图提速**：① plotly.js 本地化——`gen_chan_html` 把 CDN 换同源 `/api/plotly.js`（4.8MB 资源随源码部署，不受 trunk 清空 dist 影响），消除用户端外网 15s 卡顿；② TTL 缓存 300s + LRU 200，重复点开 <1ms；③ `?refresh=1` + 前端「🔄 刷新图」按钮供重建后手动更新。计算仍走原版 `CzscAdapter.plot_html`。
- 自测：`cargo test` 40/40；server release + trunk WASM PASS；缠论图冷 2.24s/热 <1ms；统一搜索三类 PASS；W227 E2E 11/11；轮询 7s/4次；全站 13/13；公网 200。

#### W226 · 观测条件「全部自选股」动态生效 + 自选股子目录
- 产物：`/workspace/W226_观测条件全部自选股动态生效与自选股子目录_自测与交付.md`
- 背景：用户反馈「观测条件支持对所有自选股生效，不需要展示所有的自选股票 / 自选股票支持子目录」。原版 W176「选择全部自选股」是**静态展开**进 targets（新增自选股不生效、详情罗列 253 只）；用户要**动态引用**。
- 实现（口径零偏差）：
  - **原版共享函数收敛**：`watch_service.py` 新增 `_target_records()`，把动态标记 `ALL_WATCHLIST`（全部自选股）/`BOARD_DIR`（子目录，目录名放 name）实时展开为当前自选股/板块成分，`_target_symbols()` 与 `evaluate_all` 的 `name_map` 统一改用它 → 原版网页手动检测 / 原版后台定时任务 / Rust 桥接 check 三路径同时生效；board 解析优先 tdx 快照，缺失时从 watchlist 条目 `board` 字段反查（O3 现有 9 个真实目录）。
  - **桥接脚本**：`watch_rules_panel.py` 的 `list`/`detail` 附 `dynamic_scopes`（前端只显示「动态 N 只」不罗列股票），新增只读 `resolve`（all/board/boards）。
  - **服务端**：新增 `GET /api/watch/resolve`、`/api/watch/boards`；`watch_rules/detail` handler 改走桥接脚本（原版 list_rules 口径）；白名单 `valid_wr_sec_type` 防伪造作用域。
  - **前端**：观测条件表单加「作用范围」（指定标的/全部自选股/子目录）+ 实时覆盖数预览；列表/详情动态折叠；自选股列表加「子目录」筛选 chips，`board_text()` 修复数组显示「—」。
- 验证：`cargo test --workspace` **40 passed / 0 failed**；server release + trunk wasm 通过；原版动态展开单测 4/4 + board 兜底 9 目录 PASS；写闭环 + 零残留（快照 sha256 `0595e324…` 一致）PASS，检测展开数 564=508+56 精确吻合；E2E **12/12 PASS**；全站 13/13 PASS 零 JS 异常；公网 200。
- 边界：动态标记只在 targets 存 1 条记录，不写全部自选股；静态规则与原行为完全不变；原版 mi_fav 规则同步（watch_sync.export_rules）原样导出标记，跨实例各自按本地自选股解析。

#### W225 · 用户反馈 4 项修复（详情新标签 / 个股名称与结构化研判 / 一级行业板块）
- 产物：`/workspace/W225_用户反馈4项修复_自测与交付.md`
- 背景：用户实测反馈 4 项问题——查看详情未新开标签、个股详情无股票名称且形态研判是 JSON 文本、个股主板块口径不对。
- 修复：
  - **详情新标签**：App 加 `?stock=CODE` URL 直达（对齐 `?scan_job=ID`）；扫描主表/扫描详情页「详情↗」列改 `window.open(...,"_blank")` 新开标签，名称跳转保持同标签。
  - **个股名称 + 结构化研判**：StockFullView 顶部显示「名称（代码）交易日」；高级形态（强势反包阳/缺口/低位地量）、典型K线组合（日K/周K hits，看涨红看跌绿）、主力吸筹（指标表+四层证据链+结论）由 JSON 文本改为结构化渲染。新增桥接脚本 `stock_detail_panel.py` 复用原版 `accumulation_from_result` 纯函数现算吸筹挂到 payload（口径零偏差）；新增 `vstr()` 修复字符串数组元素渲染为「—」的 bug。
  - **一级行业板块**：个股分析页「行业」列与个股详情「一级行业板块」取 `sectors` 中 `is_primary=1` 的板块名（食品加工制造），替代原 `industry.industry`（粤港澳，地域/概念口径）；一级行业板块可点跳板块钻取页。
- 验证：`cargo test --workspace` 39 passed / 0 failed；server release + trunk wasm 通过；E2E 4/4 PASS（URL直达含名称/结构化研判/一级行业/详情新标签，新标签 URL=`/rust/?stock=603236.SH`）；W224 全站冒烟 13/13 PASS 零 JS 异常；`/api/stock/full` 返回增强 payload（acc_level=观察，4 证据）；公网 health/web/direct 全 200。
- 边界：任务台账「查看详情↗」W221 已实现新开标签（实测 pages 1→2），本轮补齐的是扫描结果表「详情↗」列；吸筹现算为只读纯函数，不写库、不改评分。

#### W224 · 全量迁移最终回归验收（页面/接口/等价复用实证）
- 产物：`/workspace/W224_全量迁移最终回归验收_自测与交付.md`
- 背景：W222/W223 宣称功能维度清零后，按「自己测完备性、不轻信既有交付结论」铁律做独立最终回归验收。
- 方法：不重复逐功能比对，改从「系统整体健康度」与「等价复用断言真实性」两个独立维度复验。
- 验证结果：
  - 页面可达性 Playwright：13/13 导航页 PASS，pageerror=0、console.error=0，页面自动触发的 16 条 API 全 200。
  - 接口完备性：31/31 GET 查询接口用生产真实参数请求全部 200 且响应非空；`sector/stats`（缺 code）/`sector/bars`（n<30）首轮 400 系测试参数错误，已勘误重测通过。
  - 飞书通知实证为真等价：全市场/自选走 CLI `--bg-task-id --report` 继承 W128 通知；观测检测由 `evaluate_all(notify=)` 开关控制；**关键澄清**——原版板块页 `_bg_launch(fn=scan_market, scan_kind=None)` 走线程路径本身不发通知，故 W223 板块桥接脚本不发通知与原版一致，非缺口。
  - Excel 实证：4 sheet（汇总185列×5591行/各大指数/行业板块/三振诊断），直链 200 完整下载 5.58MB；数据治理字段 PE/PB/股息率/MACD/所属板块在 66 列扫描表齐全。
  - 回归：5 桥接脚本 venv 导入通畅；`cargo test --workspace` 39 passed / 0 failed；部署 wasm/css/server 二进制均为 W223 最新构建，服务单元环境齐全。
- 结论：未发现任何真实功能缺口或回归，全量迁移在功能与质量维度均无已知遗漏；本轮为纯验收，未改代码。

#### W223 · 板块页成分股扫描快捷入口补齐（Top10 同步分析 + 后台扫描全部成分股）
- 产物：`/workspace/W223_板块成分股扫描快捷入口补齐_自测与交付.md`
- 背景：W222 对比登记的唯一「入口形态差异」——原版板块钻取页有两个快捷按钮（分析板块成分股 Top10 / 后台扫描全部成分股），走进程内 `scan_market(universe=行业板块成分股, scan_type=sector:{name})`；Rust 此前只有扫描页建任务主路径，无板块上下文一键扫描。按全量对齐铁律补齐。
- 实现：
  - 新增 `rust/scripts/sector_scan_panel.py`：`stocks/top10/bg` 三子命令，复用原版 `get_sector_stocks`（W175 自动同步兜底）+ `scan_market(universe=...)` + `bg_task_log`，口径零偏差。Rust CLI 的 `--board` 是 tdx_local 自选板块口径，与行业板块成分股口径不同，故不走 CLI，桥接脚本直调 service。
  - 后端 3 条 API：`GET /api/sector/scan/stocks`（只读，含自动同步）、`POST /api/sector/scan/top10`（同步扫描前 10 只出结果表）、`POST /api/sector/scan/bg`（systemd-run 独立进程 + bg_task_log 台账）。板块代码归一化兼容 `881155.TI` 带后缀与 `881155` 纯数字（防注入）。
  - 终止链路统一：pkill 模式放宽为 `bg-task-id {id}`，脚本命令行附加 `--bg-task-id` 标记，保证板块扫描进程可被 `/api/task/stop` 终止兜底命中。
  - 前端 `SectorView` 补两个按钮 + Top10 结果表（代码/名称/得分/建议，名称可跳个股完整明细），写操作受 `write_guard` 保护。
- 验证：`cargo test --workspace` 39 passed / 0 failed（新增 sector_scan_tests 3 项）；server release + trunk wasm 全通过；Top10 银行板块实测 10 只成分股字段齐全、平安银行 33 分居首；后台扫描实测 `42/42`、`n_results=42`、`job_id=10`、`scan_type=sector:银行`、`scope=sector` 与原版 _bg_launch 一致；E2E 8/8 PASS（含点 Top10 结果名称跳个股详情）；测试产生的 4 个 sector job / 104 results / 2 台账精确清理，零残留（jobs=6/results=12173/ledger=13 归位）。
- 边界：至此 W222 登记的全部「入口形态差异」已清零；飞书通知/数据治理/Excel 仍为等价复用（拉起原版 CLI 继承），非功能缺失。

#### W222 · 原版/Rust 全功能详细对比 + 漏项补齐（个股评论 CRUD / 拼音联想全入口 / 扫描详情排序筛选统计）
- 产物：`/workspace/W222_全量功能详细对比与漏项补齐_自测与交付.md`
- 背景：按用户「详细对比，确保功能全面无遗漏」要求，逐项精读原版 11 页 Streamlit 入口、CLI 20+ 子命令、W185–W194 最近迭代、W156 评论/W158 拼音、W119 扫描详情与 Excel、W188/W189 表格能力，与 Rust 13 项侧栏、60+ API、桥接脚本逐项对照。
- 本次定位并补齐的真实缺口：
  - **个股评论 CRUD**：原版个股详情页底部有 `render_stock_comments`（W156），Rust 完全缺失。新增 `rust/scripts/comment_panel.py` 复用原版 `MysteryDB.add/list/update/delete_comment`，表级 JSON 备份 + `write_guard`；新增 4 条 API `/api/comment/{list,add,update,delete}`，前端个股完整明细页新增评论区块（新增/编辑/删除）。
  - **首字母联想补齐 3 个应用点**：原版 W104 应用于个股页、板块选择、观测条件多标的、添加自选股；Rust 此前仅个股页有。新增 `/api/sector/search`（复用 `pinyin::initials` 口径，行业/概念分组 + limit 白名单），板块钻取页加拼音搜索；自选股管理「加入」区、观测条件多标的编辑器复用 `/api/stock/search` 加联想下拉，选中代码统一转 `600519.SH` 展示格式。
  - **扫描详情独立页表格能力对齐**：原版 `?scan_job=ID` 详情页具备全量筛选/排序/分页；W221 详情页只有分页。本批在 `ScanDetailView` 补齐关键字筛选、8 列下拉筛选、13 字段排序（表头点击 + 升降序）、统计摘要（评分/回撤/PB/PE/股息率均值），与主扫描表口径一致。
- 验证：server release + trunk wasm + CSS 全通过；`cargo test --workspace` 全绿（新增 cmt_tests 2 项，服务端 25 passed）；评论写闭环 add→update→delete 经公网 API 正确，快照 sha256 前后一致（`bc0363b4…`），非法标的 400；E2E 8/8 PASS（评论增删改查、板块/自选/观测三处拼音联想、扫描详情排序筛选统计、移动端侧栏收起、无 JS 异常）。
- 边界：本批登记的「原版板块页 Top10/后台扫描快捷入口未同形封装」差异已由 **W223** 补齐（新增板块上下文一键扫描 + 桥接脚本 + bg_task_log 台账）；其余原版 CLI 均由 Rust 桥接脚本/系统 crontab 复用，无重复实现。

#### W221 · 用户验收反馈修复 + Web 原则落地（指数/个股独立页/板块行业口径/扫描详情独立页/表头排序分页统计/观测触发）
- 产物：`/workspace/W221_用户反馈修复与Web原则落地_自测与交付.md`
- 背景：用户列出 7 类实测问题：①大盘指数刷新后变成股票列表；②个股完整明细为空且应另起新页；③板块不是行业板块；④后台扫描没有详情页要单独打开、没有股息率、表格不支持点击排序过滤；⑤板块详情要和个股详情对齐且成分列表能点击跳转；⑥Web 原则——长表格分页+表头排序/筛选/统计、所有个股/板块/指数名称可跳转详情；⑦观测条件没有手动触发入口。
- 修复：
  - **指数**：`data.rs::indices()` SQL 曾拉全市场 `stock_kline_data`，误返 bj.920xxx 等股票。改为限定 8 只宽基指数白名单（sh.000001/sz.399001/sz.399006/sh.000300/sh.000016/sh.000905/sh.000688/sh.000852，对齐原版 `index_analysis.MAJOR_INDEXES`），后端加中文名映射并按原版顺序展示；前端指数名称可点击跳个股完整明细。
  - **个股完整明细独立页**：新增 `Tab::StockDetail` 侧栏项，`StockFullView` 移出个股分析页独立成页；加代码输入框 + 查询按钮（无快照时明确提示），跨页点名称自动跳转查询。
  - **板块行业口径**：`/api/sectors?kind=industry|concept` 按 base_code 前缀筛选（881/884=行业 321 个，885/886=概念 388 个），板块钻取页默认行业口径；成分股名称全部可点击跳个股完整明细。
  - **扫描详情独立页**：新增 `Tab::ScanDetail`，`?scan_job=ID` 新标签直达（对齐原版 W119 鉴权直达详情页），展示该 job 结果大表（名称可跳个股）+ 匹配 Excel 下载 + 分页；任务台账新增「扫描任务台账」区块，每行「查看详情↗」`window.open` 新标签。
  - **Web 原则**：扫描结果表加表头点击排序（13 字段列索引映射，重复点切换升降序）、分页（每页 50）、统计摘要（评分/回撤/PB/PE/股息率均值）；扫描明细页每页 100 分页。扫描表本就有股息率列（★股息率%，列15）与名称跳转，本批确认保留并强化。
  - **观测手动触发**：桥接脚本加 `check` 子命令（调原版 `watch_service.evaluate_all(db, notify=...)`），新增 `POST /api/watch/rule/check`，前端观测页加「🧪 运行观测检测（含飞书通知）」按钮 + 结果提示。
- **W220 遗留 bug 修正**：本轮做 check 零残留校验时发现 W220 的 `watch_rules_panel.py::restore` 有两个 bug——①`executemany` 参数用了生成器（Python 3.14 报 `parameters are of unsupported type`），②restore 分支把 `{"ok","data"}` 整包传给 `_restore_tables` 导致取不到表名（恢复从未真正生效，W220 交付文档"sha256 一致"结论实为 add/delete 互逆的假象）。已修：改 tuple + 取 `doc["data"]`，实测恢复后 sha256 精确匹配基线。W220 文档必须补记此修正。
- 自测：单测 34 passed / 0 failed；server release + trunk wasm + CSS 全通过；API 验证指数 8 只带中文名、行业 321/概念 388、check 508 行；写闭环零残留（快照 sha256 精确恢复 `6c57378…`）；E2E 24/24 PASS（指数/导航 13 项/明细独立页查询/板块行业+成分跳转/表头排序分页统计/扫描详情独立页+Excel/观测触发按钮/无 JS 异常）。
- 提交：rust_main 代码 + main 设计文档登记，均带 `[skip ci]`。

#### W220 · 观测条件规则 CRUD 补齐（新增/编辑/删除 + 多标的 + 条件编辑 + W161 同步，收官后复审缺口）
- 产物：`/workspace/W220_观测条件规则CRUD补齐_自测与交付.md`
- 背景：W204 基线 P2 明确项 + W176 多标的迭代——原版网页「定制观测条件」页（`watch_view.py::view_watch_rules_page`）有完整规则增删改（多标的编辑器 + MA/MACD/BIAS 条件编辑 + AND/OR + 启用/通知开关 + W161 规则同步 mi_fav）。Rust 端此前仅有 `/api/watch/rules`、`/api/watch/detail` 两条 GET 只读，前端 `WatchRulesView` 只展示列表与详情，无任何写入口，是继 W219 后又一处复审发现的漏登缺口。
- 方案（口径零偏差）：新增 `rust/scripts/watch_rules_panel.py` 桥接脚本，list/detail/snapshot/restore 只读 + add/update/delete 写，写操作直接调用原版 `MysteryDB.add_rule/update_rule/delete_rule` 并触发 `watch_sync.sync_after_change`（W161），不重复定义任何口径。鉴于生产库 2.9G 不做整库备份，改为**表级 JSON 备份**：写前把 `watch_rule`/`watch_condition`/`watch_rule_target` 三表快照写到 `watch_rules_backups/`（带时间戳），测试后可用 `restore` 逐行恢复。Rust fork 生产 venv python 执行（cwd=原版项目根、HOME=/tmp，spawn_blocking 隔离），新增 3 条 POST `/api/watch/rule/{add,update,delete}`，受 `MYSTERY_WRITE_ENABLED` write_guard 保护；白名单校验 metric(ma/macd/bias)×period(daily/weekly/30m/60m)×op(按指标)、标的/规则文本长度、注入防护，条件以 base64 JSON 传入。
- 前端：`WatchRulesView` 叠加「➕ 新增规则」+ 详情区「✏️ 编辑 / 🗑 删除」；表单含名称/逻辑/理由/启用/通知、标的多行文本（`代码|名称|类型`）、条件 JSON 数组文本域（字段完整对齐原版条件编辑器，入口形态为粘贴而非表单控件，能力无损）。信号双向绑定（prop:value/prop:checked + on:input/on:change），编辑态从详情载入预填。
- 自测：单测 wr_tests 5/5（枚举/op 按指标/注入/payload 合法性）；`cargo test --workspace` 34 passed / 0 failed；server release + trunk wasm + CSS 全通过。写闭环经公网 API add→确认(4→5)→update→delete 全程正确，非法枚举/注入 400、GET 写路由 405；E2E 24/24 PASS（含表单展开/编辑预填、12 导航项回归、移动端侧栏点项收起、无 JS 异常）。
- **勘误（W221 发现）**：上述"快照 sha256 写前写后一致（a06a7165…）"结论**不成立**——当时 restore 有 bug（executemany 用生成器 + 传整包 `{"ok","data"}` 导致取不到表名），恢复从未真正生效，一致系 add/delete 互逆的假象。W221 已修复 restore 并以 check 后的 hit_count 改动实测：restore 后 sha256 精确匹配基线（`6c57378…`），零残留结论至此才真正成立。
- 提交：rust_main 代码 + main 设计文档登记，均带 `[skip ci]`。

#### W219 · 自选股管理补齐（导出/导入/通达信板块同步/持仓/增删，收官后复审缺口）
- 产物：`/workspace/W219_自选股管理补齐_自测与交付.md`
- 背景：W204 基线 CLI 入口明确列出 `watchlist` 子命令（import-tdx/export/import/hold/priority/sync-boards/refresh-board-names）；复审发现原版网页「自选股」页（stock.py）确有这批写入口，而 Rust 端此前仅迁移 items/priority 两条 API，是本轮全量对齐唯一残留缺口（W215/W216/W218 交付文档均漏登）。priority 已在 W192 迁移，本批补齐其余。
- 方案（口径零偏差）：新增 `rust/scripts/watchlist_panel.py` 桥接脚本，9 子命令 overview/export/import/import-tdx/sync-boards/refresh-board-names/hold/add/remove 全部调用原版 `mystery.services.watchlist` 函数（导出 5 格式、导入 6 格式×2 模式、板块增量/覆盖同步、持仓、增删），本脚本不重复定义任何口径。写操作统一在脚本内先备份 `watchlist.json`/`tdx_boards.json` 到 `watchlist_backups/`（带时间戳）。Rust fork 生产 venv python 执行（cwd=原版项目根、HOME=/tmp 绕开 czsc 缓存权限，spawn_blocking 隔离）。
- 后端：AppState 新增 `watchlist_script`（env `MYSTERY_WATCHLIST_SCRIPT` 可覆盖）。`GET /api/watchlist/overview` 只读聚合（已同步/可用板块、只数、持仓数）；`GET /api/watchlist/export?fmt=` 只读导出（json/csv/txt/ths/tdx）；`POST /api/watchlist/{import,import-tdx,sync-boards,refresh-board-names,hold,add,remove}` 写操作受 `MYSTERY_WRITE_ENABLED` 保护，格式/模式/代码白名单 + 导入文本 base64 传递（≤2MB）+ 防注入，非法 400。
- 前端：`WatchlistOpsView` 叠加在「自选股」页（WatchlistTierView 与 WatchView 之间），4 操作块：导出 5 按钮（Blob `<a download>` 浏览器下载）、导入（textarea 粘贴 + 格式/方式 select + 确认导入 + 从通达信 zxg.blk 导入）、板块同步（同步/刷新名 + 概览统计）、增删自选。样式 `.wl-ops-grid/.wl-op-block`。
- 验证：后端单测 wl_tests 3/3（导出格式/导入格式模式/代码注入防护）；`cargo test --release --workspace` 全绿（29 passed）；前端 trunk 通过；API 实测 overview 253/11、export 5 格式、非法格式 400、GET 写路由 405；写闭环 add→确认→remove 经公网 API 全程正确、生产 watchlist.json sha256 与基线逐字节一致（零残留）；E2E 34/34（API 3 + 管理区标题/4块/5导出按钮/textarea/2 select/6 写按钮/统计/CSV 真实下载 + 桌面无JS异常 + 7页全回归 + 12导航 + 移动端侧栏打开→点项收起→管理区渲染→无JS异常）。
- 边界：导入入口用文本框粘贴而非文件上传（CLI import 全部格式能力无损，仅入口形态差异）；O3 无 TDX blocknew 源，sync-boards/import-tdx 走原版优雅返回（0 板块/未找到）；所有写操作受 write_guard 保护、写前备份，与原版行为一致。

#### W218 · 运行时配置覆盖层网页读写 5 组（收官后补齐 W212 写操作边界）
- 产物：`/workspace/W218_配置覆盖层网页读写_自测与交付.md`
- 背景：全量规格复审定位到 W212 如实标注的最后一处写操作边界——系统状态页 5 组运行时配置覆盖层仍走原版 CLI/Streamlit，Rust 端只读；原版 W74 明确要求「参数可在网页修改并一键还原默认值」，W204 基线 P1 点名「系统状态含共振口径面板」。补齐后达成真正全对齐。
- 5 组：resonance(W74,7字段) / wave3(W75/W76,4) / candle(W82,5) / sector(W85,5) / yearline(W178,32，来自 core.PARAM_FIELDS)。均为纯 JSON 覆盖层（`<repo>/data/*.json`，不写业务库）。
- 方案（口径零偏差）：新增 `rust/scripts/config_panel.py` 桥接脚本，3 子命令 overview/save/reset 全部调用原版 `runtime_settings`/`analyze` 的 `*_options_display/defaults/override_exists` 与 `save_*_override`/`clear_*_override`（原子写 `.tmp`→replace、只存白名单字段），写前自动备份覆盖层到 `config_backups/`（带时间戳）。Rust server fork 生产 venv python 执行该脚本（cwd=原版项目根、HOME=/tmp 绕开 czsc 缓存权限，spawn_blocking 隔离）。
- 后端：`GET /api/config/overview` 只读聚合；`POST /api/config/save {group,opts}` / `POST /api/config/reset {group}` 写操作受 `MYSTERY_WRITE_ENABLED` 保护，group 白名单非法 400。AppState 新增 `repo_dir`/`config_script`（env `MYSTERY_REPO_DIR`/`MYSTERY_CONFIG_SCRIPT` 可覆盖）。
- 前端：`ConfigPanelView`（系统状态页）5 组 `<details>` 折叠面板，字段元数据驱动控件（select/number/text）+ 当前生效 vs 生产默认对比表 + 保存/一键还原按钮。修复两处 Leptos 响应式陷阱：组列表渲染包进 `move ||` 闭包、取 overview 的 `data` 层而非顶层 `ok/data`。
- 验证：后端编译+单测 1/1（白名单含注入）；前端 wasm+trunk 通过；E2E 23/23（5组字段表行数 8/5/6/6/33、53控件、双按钮、全回归、移动端）；写闭环 save→生效→恢复；**零残留**：生产 4 组覆盖层 save 测试后 sha256 与基线逐字节一致，candle 保持不存在（resonance 生产自定义态 off/1.2 绝不 clear，只 save→原样恢复）。
- 边界：配置写入复用原版函数口径绝对一致；备份目录随写操作累积不自动 GC（同原版）；观测条件增删改原版 Web 亦无独立写入页（走 CLI），不在范围。至此 W212 标注的写操作边界已补齐。

#### W217 · 缠论交互图复用原版 czsc plot_html（rust_main 6643070，收官后对齐增强）
- 产物：`/workspace/W217_缠论交互图复用原版czsc_plot_html_自测与交付.md`
- 背景：W216 如实标注的最后一处功能降级——原版 plotly 缠论交互图（日/周/月）未用 Rust 重绘，Rust 仅结构文本降级；本批补齐，达成真正全对齐。
- 方案（同源复用，不重算）：原版 `CzscAdapter.plot_html()` 已能生成自包含 plotly HTML（K线+MA+分型/笔/中枢盒，失败降级 lightweight），原版 Web 每天即此链路；Rust server 进程本身是 ubuntu 用户（db 可写），在 spawn_blocking 里 fork 生产 venv python 内联脚本 `AnalysisService.market.fetch_bars → CzscAdapter.plot_html` 取 stdout HTML，`HOME=/tmp` 绕开 czsc 缓存权限，无需改原版代码/提权。
- 后端：`AppState.venv_python`（CLI 同目录推导，`MYSTERY_VENV_PYTHON` 可覆盖）；`GET /api/stock/chan-image?symbol=&freq=` 返回 text/html；symbol 白名单（字母数字+至多一个点 5~12 字符）、freq 白名单(1d/1w/1M) 非法 400；sys.argv 传参防注入。
- 前端：`StockFullView` 缠论区加「📈 缠论交互图」按钮，展开 iframe 指向 chan-image，日/周/月切换自动重载、可收起；结构文本/中枢表保留作降级对照。
- 验证：后端/前端编译通过；单测 2/2（白名单）；API 实测 600872.SH→200/text-html/236KB/2s，非法参数 400；图表结构含 candlestick+11 scatter+8 rect(中枢盒)+bar+table，与原版同源；公网 HTTPS 200；Playwright E2E 24/24（API6+按钮/iframe/src/加载/收起+P3八区+6页回归+移动端+无JS异常）。
- 边界：图由原版 czsc 生成、plotly.js 走 CDN；首次约 2s、每次请求重算（未加缓存，避免盘后 K 线代际不一致）。至此 W216 标注的最后一处功能降级已补齐。

#### W216 · P3 个股完整明细 + 数据治理核对（rust_main e45e01d，分批迁移收官）
- 产物：`/workspace/W216_P3_个股完整明细与数据治理核对_自测与交付.md`
- 数据治理结论：W185(盘中日K污染防护)/W186(PE/PB补齐)/W187(估值股息率)均为扫描链/数据层逻辑，随 launch_scan 复用的原版 czsc-mi CLI 继承；payload 已含 dividend_yield/dividend_per_share/PE/PB，验证 W187 生效；Rust 不重写避免双份处理。
- 个股明细：data.rs::latest_payload(symbol) 按 job_id DESC 取最新快照；API `GET /api/stock/full?symbol=` 返回完整 payload(mystery/chan/macd/candlestick/financial)；前端 `StockFullView` 叠加个股页，渲染原版8区(缠论结构日/周/月切换+中枢表、主升浪8项、判定依据/平台/阶段、分析明细/高级形态/K线组合、30/60MACD、主力吸筹)。
- 缠论边界：原版 plotly 交互图为 czsc 重型产物，纯 Rust WASM 不重写；以「结构文本+中枢列表」对齐原版降级展示，数据同源。
- 验证：后端+前端编译通过；stock/full 实测字段齐全；Playwright E2E 21/21（8区渲染+周线切换+6页回归+移动端+无JS异常）；板块强度单独复核 709 行。
- 里程碑：P0(首字母/扫描全字段/Excel) + P1(真三振池/板块强度/系统状态/观测条件/250参数/数据维护) + P2(定时任务/飞书核对/自选股分级) + P3(个股明细/数据治理核对) 全部分批迁移完成，侧栏12项全可用。

#### W215 · P2-b 飞书通知核对 + 自选股分级W192（rust_main 2f9f7cd）
- 产物：`/workspace/W215_P2-b_飞书通知核对与自选股分级_自测与交付.md`
- 飞书结论：通知触发在 cli.py(scan完成/watch detect)/watch_service.py(观测命中)；Rust launch_scan 未带 --no-notify，通知随 CLI 复用完整继承；W191 三类机器人为 env/文件配置无 Web 页——故飞书发送**不在 Rust 重写**（避免双份通知）。
- 自选股分级：新增 `watchlist.rs`（list_items 只读 watchlist.json/norm_priority；tier_of held 恒最高挡；set_priority 写复用 CLI `czsc-mi watchlist priority` 不直接改 json）；API `GET /api/watchlist/items`（253条 symbol/name/source/board/held/priority/tier）+ `POST /api/watchlist/priority`（写，代码格式校验）；前端自选股页叠加 `WatchlistTierView`（253只表格+六档筛选chip+勾选+级别下拉+应用）。
- 验证：watchlist 单测 2/2；Rust vs Python 对 O3 真实 watchlist 253只 symbol集合一致+四字段零差异+tier分布 P9=242/held=11；写闭环设 600872.SH priority=1→tier=P1→恢复零残留；Playwright E2E 15/15（含五档chip、253表、P9筛选、P0/P2 回归、移动端、无JS异常）。
- 边界：飞书发送/机器人配置随 CLI 继承未重写；daily-rebuild/valuation-sync 仍走原版CLI/cron；P3(个股图表+数据治理)未开始。

#### W214 · P2-a 定时任务管理页（rust_main 29c203b，侧栏全迁移）
- 产物：`/workspace/W214_P2-a_定时任务管理页_自测与交付.md`
- 核心：新增 `mystery-server/src/cron.rs`（纯 Rust 复刻 cron_manager.py：entry_id=整行UTF-8 SHA1前12位、parse_crontab 识别env/纯注释/禁用行、valid_schedule、set_enabled 注释/取消注释只改目标行、add_job/remove_job）；API `GET /api/cron/list`（只读）+ `POST /api/cron/toggle|add|remove`（写，write_guard）；前端 `CronView`（任务表+友好名映射+启停/删除二次确认+新增表单，env行过滤）；侧栏 take/skip 11→12，Cron 标记已迁移，待迁移组空时整组隐藏。
- 验证：cron 单测 3/3（SHA1 job_id 对 Python 金标逐条一致）；Rust vs Python 对 O3 真实 crontab 13 条 job_id 集合一致 + 五字段零差异；写操作闭环 add→toggle→remove 后 crontab 与操作前 diff 零残留；Playwright E2E 17/17（含12项全迁移、待迁移组隐藏、13条任务表、友好名、job_id 12位hex、P0/P1 全回归、移动端侧栏收起、无JS异常）。
- 边界：写操作真实改 crontab（与原版一致）；job_id 基于整行，启停会变 id（前端刷新拿最新 id）；飞书/CLI/图表/数据治理属 P2 剩余/P3。
- 里程碑：侧栏 12 项全部迁移完成，待迁移组隐藏。

#### W213 · P1-d 数据维护页八类重建+任务终止（rust_main eb62c4e，P1 收官）
- 产物：`/workspace/W213_P1-d_数据维护页八类重建与任务终止_自测与交付.md`
- 核心：新增 `GET /api/rebuild/targets`（8类元数据对齐原版 REBUILD_TARGETS）+ `POST /api/rebuild/start`（write_guard+target白名单+days限界30~2000+systemd-run 拉 `czsc-mi rebuild --target X --bg-task-id`+台账）；前端 `DataOpsView`（快速项indexes/stocks按钮、耗时项6类下拉+天数+跳过股息、后台任务终止复用 /api/task/stop、台账30条）；侧栏 take/skip 10→11，DataOps 移入已迁移组，待迁移仅 Cron。
- 边界：八类重建是真实写操作（与原版一致，耗时项建议收盘后）；Cron 归 P2；飞书/CLI/图表/数据治理属 P2-P3。
- 验证：后端+前端 release 编译通过；安全校验非法 target/days/task_id 均 400；写操作 E2E 触发 indexes 重建 task c3f25591 → systemd-run 独立 unit → 台账 status=done 1/1、日志「8拉齐/0失败 elapsed7.82s」；Playwright E2E 17/17（含8类目标、target集合对齐、台账13行、P0/P1 回归、移动端侧栏收起、无JS异常）。
- 排障：初版 view! 外一次性 targets.get() 致数据全空(12/17)，改为闭包内读取随 signal 重渲染(17/17)。
- P1 收官：W210 真三振池 / W211 板块强度 / W212 三页只读 / W213 数据维护——W204 六个缺失页全部迁移完成。

#### W212 · P1-c 系统状态/观测条件/250战法参数三页只读迁移（rust_main 177ef5b）
- 产物：`/workspace/W212_P1-c_系统状态观测条件250参数_自测与交付.md`
- 核心：新增 `GET /api/system/status`（14项运行配置，guard_sql 保护，库内K线最新日取 MAX(date)）；前端 `SystemView`（配置表+任务台账12条）/`WatchRulesView`（观测条件4条规则+点行展开 conditions/targets/reason）/`YearlineView`（W178 口径 250战法8项默认参数只读）；侧栏 take/skip 由 7 扩到 10，System/WatchRules/Yearline 移入已迁移组，待迁移组仅 Cron/DataOps。
- 边界：三页均只读，参数覆盖层/观测条件增删改仍走原版 CLI/Streamlit；Cron/DataOps 属 P1-d 未开始；飞书/CLI/图表/数据治理属 P2-P3。
- 验证：后端+前端 release 编译通过；API 实测 system/status 14项、watch/rules 4条、task/list 12条、detail 各规则 conds/targets 有值；Playwright E2E 15/15（含三页渲染、侧栏分组、详情展开、P0/P1-a/P1-b 回归、移动端侧栏收起、无JS异常）。
- 排障：重启漏 MYSTERY_WEB_DIR 致 /rust/ 404，补齐完整环境变量集后恢复 200。

#### W211 · P1-b 板块强度表（rust_main）
- 产物：`/workspace/W211_P1-b_板块强度表_自测与交付.md`
- 核心：新增 `mystery-core/src/sector_strength.rs`（industry_score=MA20乖离+10日涨幅+量能比 0~25；change_pct 近5/10/20日）复刻 `core/resonance.py`；`data.rs::sector_kline_recent()` 一次 SQL 拉全板块最近 66 交易日 K线（DISTINCT 阈值）；`GET /api/sector/strength` 遍历 active 板块按 ths_ 规范化算分降序返回 709 条，代码格式保留 meta 原始；新增 `SectorStrengthView` 页面，点「钻取↗」经 context 跳板块钻取页。侧栏移入已迁移组（take/skip 7）。
- 验证：Rust 单测 3/3；对原版 `_sector_strength_table` 金标 709 条全量对拍，代码集合一致 + 强度分/近5/10/20日% 四字段零差异；Playwright E2E 6/6（含钻取跳转+P1-a 回归）。
- 结构：强度分核心 / 聚合API / 前端页 / 全量对拍

#### W210 · P1-a 真三振池 + W193/W99 筛选（rust_main）
- 产物：`/workspace/W210_P1-a_真三振池与W193W99筛选_自测与交付.md`
- 核心：新增 `resonance.rs` 纯 Rust 复刻 `resonance_diag.py` 六门闩（row_gates/all_but_market/only_market_mismatch），读 payload.mystery.resonance 不重算判据；`/api/scan/table` 加 `signal=all_but_market/market_mismatch`（payload 层过滤、拉全量再筛）；新增 `ResonanceView` 真三振池页（最近 job 的 true_resonance，点名称进详情），侧栏移入已迁移组。W95 高位风控 soft/off 放宽口径同步。
- 验证：Rust 单测 2/2；对 job6 全量 5589 条 Rust API 与 Python 命中集合逐项一致（abm=1/mm=0/tr=1，均 600941.SH）；Playwright E2E 7/7（真三振池页+两筛选选项+点W193命中1条）。
- 结构：六门闩模块 / 筛选接入 / 真三振池页 / 对拍自测

#### W209 · P0-3 Excel 报告下载（4 sheet / 65+ 列 / MACD 明细，rust_main）
- 产物：`/workspace/W209_P0-3_Excel报告下载_自测与交付.md`
- 核心：`GET /api/scan/reports` 扫描 output 目录列出 `扫描报告_job{id}_{date}.xlsx`（返回 url 指向 nginx `/reports/` 直链，已配 Content-Disposition+sendfile，对齐 W189）；前端扫描页「📥 Excel 报告下载」区列出最近 12 份（job#/日期/KB，当前 job 高亮，`<a download>` 直链下载）。架构决策：复用生产 Python 生成的 Excel（openpyxl 4-sheet/185 列/MACD 明细已对齐），Rust 只做下载入口，零新增依赖。报告由后台扫描 `--report` 自动生成。
- 验证：真实 xlsx openpyxl 复核 4 sheet（汇总/指数/板块/三振诊断）+ 汇总 185 列含 MACD 全套；下载直链 200 / 5.5MB / 正确 xlsx MIME；Playwright E2E 7 项通过 + P0-2 表格 66 列回归 OK。
- 结构：报告列表 API / 前端下载区 / 规格对齐 / E2E 自测

#### W208 · P0-2 扫描结果全字段 + 名字链接 + 表格冻结（rust_main）
- 产物：`/workspace/W208_P0-2扫描结果全字段_自测与交付.md`
- 核心：`mystery-server/src/scan_table.rs` 纯 Rust 复刻原版 `_scan_table_data`/`result_fields`/`turnover_tag`/`bc_resonance`/`accumulation`，单个 payload_json 派生 **66 列**（含 ★速览6列/三浪/250/吸筹/年线7项/主升浪8项），只读字段不重算；`data.rs::scan_payloads()` + `GET /api/scan/table` 返回 `{columns,rows,n}`。前端 ScanView 全量渲染：名称/详情列可点直达个股（跨页 context 自动查询）、序号+名称 CSS 冻结、W188 表头筛选（8列下拉+关键字+清除）、W189 全量排序（13字段升降序）。详情链接口径：原版带 nav_key/at token，Rust SPA 改稳定 `?stock=`。
- 验证：Rust workspace 全绿（新增 scan_table 3 项 + 金标逐列对拍，66 列顺序与值与 Python `_scan_table_data` 完全一致，含 round(3.55,1)=3.5 half-even）；Playwright E2E 16/16（桌面+手机，表头66列/★列/冻结/名字链接跳详情/筛选/排序/侧栏收起）；公网 wasm/css/api 200、Streamlit 200 未受影响。
- 结构：派生模块 / 数据层+API / 前端表格 / 与 Python 对拍 / E2E 自测

#### W207 · P0-1 首字母搜索联想（对齐原版 W104，rust_web commit 5cddda8）
- 产物：`/workspace/W207_P0-1首字母搜索联想_自测与交付.md`（rust_web commit `5cddda8`）
- 核心：`pinyin.rs` 用 pypinyin 0.55 预生成 1426 汉字首字母表（`pinyin_table.tsv` 12KB，include_str! 编译进二进制，零新增依赖）；`/api/stock/search?q=&limit=` 查 `stock_industry_info` 全市场 5589 只，OnceLock 缓存全表零 DB 往返。语义对齐 Python W104 `initials/matches`：gzmt→贵州茅台、bd→34命中、tcl→3、xyz→6，命中集合与原版逐项一致（排序做了前缀优先优化）。前端个股分析页输入即搜、下拉候选（名称·代码·首字母）、点选填代码并自动查询，支持中文/代码/首字母三种查法。
- 验证：Rust 单测 2 项 + Playwright E2E 11/11（桌面联想/点选/详情加载/中文/代码/无结果/手机端联想+抽屉共存）；原版 Python 逐项对照命中集合一致；现网 wasm/css 200、Streamlit 200。
- 结构：拼音表生成 / 后端端点 / 前端联想 / 与原版对拍 / E2E 自测



#### W206 · 手机端侧边栏改抽屉，点导航后自动收起（rust_web commit 76fc664）
- 产物：`/workspace/W206_手机端抽屉导航修复与规格校准_交付说明.md`（rust_web commit `76fc664`）
- 核心：移动端(<760px)侧栏由固定栏改 fixed 抽屉，默认 translateX(-105%) 隐藏；点导航项 set_tab 切页同时 set_drawer_open(false) 自动收起；加汉堡按钮(内容区左上)打开、关闭按钮与遮罩层，点遮罩可关；桌面端样式零变化。
- 验证：Python Playwright 手机视口 390x844 真机 E2E 7/7 通过（默认隐藏/汉堡打开/遮罩显示/点导航收起/页面切换/点遮罩关闭），截图留证；公网新 wasm+css 200，现有 Streamlit 200 未受影响。
- 结构：修复动机 / 抽屉实现 / E2E 自测 / 提交推送



#### W195 · W195 交付说明：czsc_mi 全栈 Rust 重构 M1（严格 Leptos WASM / 方案 C）
- 产物：`W195_全栈Rust重构M1_LeptosWASM_Axum_交付说明.md`
- 核心：Cargo.toml / rust-toolchain.toml / .gitignore / README_RUST.md crates/mystery-core    纯计算核心SMA/EMA/MACD + 3 单测，native+wasm 双端
- 结构：一、关键纠偏（与 gemmi 分析不同） / 二、前置：GitHub SSH 打通 / 三、M1 交付内容（rust/ 子目录，不污 / 四、构建验证（O3 隔离，不影响现有服务） / 五、Git 提交（均从 O3 推送至 rus / 六、后续（M2/M3） / 七、常用命令

#### W196 · W196 交付说明：czsc_mi 全栈 Rust 重构 M2a（指标层迁移 + pandas 金标逐字节对拍）
- 产物：`W196_全栈Rust重构M2a_指标层迁移_交付说明.md`
- 核心：把 Python mystery.core.indicators.enrich_indicators 的全部 45 个数值列迁到 Rust mystery-core::indicators，并要求对 3 只金标股逐字节对齐 pandas 3.0 的输出。 - 结果：97650 个值3 股 × 45 列 × ~728 行全部精确匹配，0 偏差。
- 结构：一、本轮目标与结果 / 二、实现内容 / 三、三个关键技术攻坚（决定了"逐字节"能否达 / 四、验证记录（O3 隔离，低优先级编译） / 五、提交 / 六、后续（M2b / M3） / 七、常用命令

#### W197 · W197 交付说明：czsc_mi 全栈 Rust 重构 M2b（评分链迁移 + 终态对拍）
- 产物：`W197_全栈Rust重构M2b_评分链迁移_交付说明.md`
- 核心：在 M2a 指标层45 列逐字节对齐基础上，把 评分链迁到 Rust mystery-core::scoring，并以金标终态为准逐字段对拍。 - 结果：3 只股全部字段对齐 Python 真实评分链，终态综合评分 0 / 49 / 0 与 gold_.json 完全一致。
- 结构：一、目标与结果 / 二、金标样本覆盖（关键） / 三、实现内容 / 四、验证记录（O3 隔离，低优先级） / 五、提交 / 六、后续（M2c / M3） / 七、常用命令

#### W198 · W198 全栈 Rust 重构 M2c —— 展示型规则迁移交付说明
- 产物：`W198_全栈Rust重构M2c_展示型规则迁移_交付说明.md`
- 核心：在 M2a 指标层、M2b 评分链之上，把 4 类不进综合评分的展示型规则迁到 Rust mystery-core::display，
- 结构：一、结论 / 二、迁移范围 / 三、对拍结果 / 四、两个关键攻坚点 / 五、验证与合规 / 六、下一步（M3）

#### W199 · W199 全栈 Rust 重构 M3（第一步）—— 真实数据看板交付说明
- 产物：`W199_全栈Rust重构M3第一步_真实数据看板_交付说明.md`
- 核心：- 新增 data.rs：只读数据访问层，通过现有 SQL-over-HTTP 通道scripts/sql_server.py读真实库。 用 std::net::TcpStream 手写极简 HTTP/1.1 POST，零新增第三方依赖因 O3 的 aarch64 离线缓存缺 reqwest/quinn。
- 结构：一、结论 / 二、做了什么 / 三、端到端验证（O3 真实数据） / 四、技术取舍 / 五、为什么暂不切流下线 Streamlit / 六、常用命令

#### W200 · W200 全栈 Rust 重构 M3b —— 只读展示迁移交付说明
- 产物：`W200_全栈Rust重构M3b_只读展示迁移_交付说明.md`
- 核心：复用 M3 的 SQL-over-HTTP 通道std::net::TcpStream 手写 HTTP，指向真实主库 /home/ubuntu/stock/data/db/mystery_cache.db。 - data.rs 新增只读查询方法：scan_jobs / scan_results信号过滤 + 最低分 + 限量/ scan_payload / sectors / sector_stats / sector_bars / sector_stocks / watch_rules / watch_conditions / watch_targets / stock_financial / stock_industr
- 结构：一、结论 / 二、做了什么 / 三、端到端验证（O3 真实主库） / 四、技术取舍 / 五、为什么暂不切流下线 Streamlit / 六、常用命令

#### W201 · W201 全栈 Rust 重构 M3c —— 后台任务编排交付说明
- 产物：`W201_全栈Rust重构M3c_后台任务编排_交付说明.md`
- 核心：- data.rs：台账读写 scan_tasks / log_task_start / mark_task_interrupted复用 SQL-over-HTTP execute，支持写；新增纯 std 的 local_iso_now对齐 Python isoformattimespec='seconds'，MYSTERY_TZ_HOURS 可覆盖、new_task_idurandom 8 位 hex；SqlRes - MYSTERY_WRITE_ENABLED 总开关，默认关闭；未开启时 start/stop 一律 403。
- 结构：一、结论 / 二、关键设计：迁编排层，不迁引擎 / 三、做了什么 / 四、隔离验证（生产库零写入） / 五、为什么暂不切流下线 Streamlit / 六、常用命令

#### W202 · W202 全栈 Rust 重构 M3d —— 灰度切流方案与 O3 隔离验证交付说明
- 产物：`W202_全栈Rust重构M3d_灰度切流方案与隔离验证_交付说明.md`
- 核心：本步产出 O2 生产可直接使用的灰度切流部署配置，并在 O3 用真实主库完成隔离验证。
- 结构：一、结论 / 二、架构探查（切流方案的事实基础） / 三、交付的部署配置（`rust/deploy / 四、灰度路径（两种方案，先 A 后 B） / 五、O3 隔离验证结果（真实主库） / 六、提交状态 / 七、完整里程碑回顾 / 八、下一步（需你决策）

#### W203 · W203 O3 双版本体验部署 —— 访问说明
- 产物：`W203_O3双版本体验部署_访问说明.md`
- 核心：- location /rust/ → proxy_pass http://127.0.0.1:18620/末尾 / 剥离 /rust/ 前缀 - location /api/ → proxy_pass http://127.0.0.1:18620Streamlit 不用 /api/，无冲突
- 结构：一、两个版本的地址（现在就能访问） / 二、当前状态（全功能已开启） / 二·补充：为什么开放写操作不影响原服务 / 三、本次做了什么（技术说明） / 四、验证结果 / 五、回滚（恢复单版本） / 六、写操作已开放 —— 体验时的两点提醒

#### W204 · 原版本（czsc_mi Python/Streamlit）完整规格基线 — 全量迁移对照
- 产物：`W204_原版本完整规格基线_全量迁移对照.md`
- 核心：## 一、前端入口与页面全景Streamlit app.py
- 结构：一、前端入口与页面全景（Streamlit  / 二、首字母搜索联想（`core/pinyin / 三、表格规格（前端 + Excel） / 四、CLI 入口全景 / 五、定时任务与飞书通知 / 六、Rust 版现状 vs 原版 — 差距总 / 七、最近新增功能（W185–W194，Rus / 八、全量迁移优先级建议（待确认）

## 十四、扫描 / 策略 / 展示层（62 份）

#### W68 · W68 三浪主升策略扫描 — 交付说明
- 产物：`W68_三浪主升策略扫描_交付说明.md`
- 核心：测试：430 passed, 15 deselected, 0 failed新增 39 项
- 结构：一、需求逐条落地 / 二、新增/修改文件 / 三、分层边界（关键） / 四、实测（2026-11-06 行情，只读） / 五、使用

#### W69 · W69 交付说明：三浪主升结论合并进扫描结果
- 产物：`W69_三浪合并扫描结果_交付说明.md`
- 核心：W68 的 czsc-mi wave3 保留为独立只读 CLI，但同一套规则自 W69 起 已合并进 czsc-mi scan：一次扫描，CLI / 日报 / Web 同时能看到三浪结论与组合总风险，不必再单独跑一次策略扫描。
- 结构：一、做了什么 / 二、验证结果 / 三、使用 / 四、改动文件（12 个）

#### W71 · W71 三振实现审计修复 — 交付说明
- 产物：`W71_三振审计修复_交付说明.md`
- 核心：边界不变：不改综合评分公式、不改三类信号、不改 AnalysisResult、不改 RULE_VER、不改表结构。
- 结构：一、改了什么（只收紧/纠偏，不放宽触发条件） / 二、最关键的结论：信号不是死的 / 三、验证 / 四、保留待你拍板（本次未执行） / 五、文件

#### W72 · W72 三振共振口径参数化 · 交付说明
- 产物：`W72_共振口径参数化_交付说明.md`
- 核心：采用「默认零变化 + 显式开关 + 真实历史金标对拍」，不擅自切换会改变信号语义的默认口径。 架构约束：core 零 IO——口径由 services/analyze.py 从 5 个 MYSTERY_RESONANCE_ env 读后注入，core 只吃 options。
- 结构：一、先确认：W71 修改已在生产生效（只读复 / 二、本次改了什么（建议 5 / 7） / 三、历史金标对拍（生产库 `sh.00000 / 四、改动文件 / 五、验证 / 六、使用 / 七、保留待拍板（本次仍未设默认）

#### W77 · W77 交付说明：后台扫描记录在「最近任务」中看不到
- 产物：`W77_后台扫描记录可见性修复_交付说明.md`
- 核心：完成 / 失败 / 页面清除写终态；超时 running 自动标 ⚠️ 中断，每次启动裁剪保留 200 条。 进度、扫描 job、开始、更新、备注，服务重启后仍可查；任务终态触发一次全页刷新，
- 结构：一、诊断结论（四条根因叠加） / 二、修复内容 / 三、验证结果 / 四、使用与回滚 / 五、备注

#### W78 · W78–W81 升级与优化交付说明（czsc_mi v0.10.37 → v0.10.40）
- 产物：`W78-W81_升级与优化交付说明.md`
- 核心：## W78：czsc 1.0.2 升级先隔离验证再上生产
- 结构：执行总览 / W78：czsc 1.0.2 升级（先隔离验 / W79：扫描 job 可解释性 / W80：日报字段对齐 / W81：数据质量审计接入日更/周更 / 验收结果 / 待办与建议

#### W82 · W82 典型 K 线组合形态分析 · 交付说明（v0.10.41）
- 产物：`W82_典型K线组合形态分析_交付说明.md`
- 核心：多方炮、仙人指路、早晨之星、黄昏之星、红三兵、三只乌鸦、锤头线、射击之星、
- 结构：需求达成 / 10 个形态 / 架构（四层，守住既有约束） / 验收结果 / 使用说明 / 备注

#### W84 · 交付说明：W82 / W83 / W84（czsc_mi 形态与指数分析增强）
- 产物：`W84_各大指数分析交付.md`
- 核心：把你的笔记做成 W82「多方炮」的深化：新增 3 种重点变体 + 1 个「蓄势待确认」态，并把每条「重点观察」量化成结论落到报告/网页。
- 结构：一、你的「多方炮重点研究」→ W83（已落地 / 二、你的新需求 → W84（各大指数分析） / 三、验证 / 四、版本与提交

#### W85 · 交付说明：W85 / W86（行业板块关注跟踪 + 主力建仓／吸筹分析）
- 产物：`W85_W86_行业板块与主力吸筹分析_交付说明.md`
- 核心：板块强度禁止用成分股抽样代替指数，直接复用真实板块指数 K 线：
- 结构：一、你的两条需求 → 落地对照 / 二、需求 1 → W85 行业板块关注跟踪 / 三、需求 2 → W86 主力建仓／吸筹分析 / 四、架构约束（明确没动什么） / 五、验证 / 六、版本与提交 / 七、使用与后续建议

#### W87 · 交付说明：W87（板块钻取页增加板块分析内容）
- 产物：`W87_板块钻取增加板块分析内容_交付说明.md`
- 核心：在 Web「板块钻取」页补齐板块自身的研判内容，口径与每日报告的「行业板块」区块一致同日报 / 同 W85 / 同 W86。若「同」后面指的是别的页面或内容，告诉我再补。
- 结构：一、需求与理解 / 二、钻取页新增的板块分析内容 / 三、实现 / 四、验证 / 五、版本与提交 / 六、使用说明

#### W88 · W88 交付说明 · 坚持 5579 只全部要三浪结论
- 产物：`W88_全量三浪收尾内存优化与独立进程_交付说明.md`
- 核心：你要求不靠限流换稳定，5579 只全部要三浪结论，并立项做两项改造。两项都已落地： 口径零变化：wave3.evaluate 参数逐项对齐旧路径；组合层同一段代码、对全部 assessment 原地重算 scale_down含非候选置零；评分 / 信号 / 缓存键 / RULE_VER 未动。新增测试把新旧两条路径的完整返回做 JSON 逐字段对拍。
- 结构：一、做了什么 / 二、改了哪些文件 / 三、线上变更（均已执行） / 四、验证结果 / 五、怎么启动全量扫描（5579 只） / 六、风险与回滚 / 七、复盘补充：11-12 那次的结局

#### W88 · W88：5579 只全量三浪评估 + 后台扫描脱离 Web 生命周期
- 产物：`W88_技术文档_全量三浪收尾与独立进程.md`
- 核心：11-10 与 11-12 停在完全相同的 3506 只，说明不是偶发崩溃，是收尾推进到
- 结构：一、三次失败的复盘（决定性证据） / 二、W88-1：收尾内存优化（流式逐票评估） / 三、W88-2：Web 按钮改独立进程 / 四、线上配置（用户诉求：全部要三浪结论） / 五、验证与回滚 / 六、未覆盖 / 后续可选

#### W89 · W89：阶段化流式全市场扫描与分批落盘（v0.10.47）
- 产物：`W89_技术文档_阶段化流式扫描.md`
- 核心：用户质疑：为什么不按大盘 → 板块 → 个股的顺序、每个标的一次做完完整分析、
- 结构：1. 问题：为什么过去「不能」分批落盘 / 2. 解法：四阶段流水线 + 全局层 SQL / 3. 阶段顺序与「每个标的分析完整」 / 4. 分流条件（零回归） / 5. 配置项 / 6. 口径一致性 / 7. 测试与验证 / 8. 已知边界

#### W89 · W89 交付说明：阶段化流式扫描与分批落盘（v0.10.47）
- 产物：`W89_阶段化流式扫描与分批落盘_交付说明.md`
- 核心：严格按要求的顺序分四阶段，每阶段内 每 10 只一批落盘： ② 板块关注板块：价格/形态/强度/吸筹/强相关个股
- 结构：一、为什么过去「不能」分批落盘（诚实回答） / 二、改造内容（新增 `mystery/ser / 三、口径零变化 / 四、分流条件（零回归） / 五、验证结果 / 六、线上已执行 / 七、配置项 / 八、现在怎么用 / 九、需要你知道的两处边界

#### W90 · W90 · 报告表格「详情链接挂到股票名称」+「冻结名称列」
- 产物：`W90_技术文档_报告表格名称链接与冻结列.md`
- 核心：- 纯函数 _scan_table_data 字段不变既有测试 test_scan_table_shows_signal_flags 零改动：仍产出含「详情」URL 的字典行。 - 新增渲染层纯函数 _name_link_rowstable_data：
- 结构：需求 / 改造内容 / 测试 / 上线

#### W90 · W90 交付说明 · 报告表格「详情链接挂到股票名称」+「冻结名称列」
- 产物：`W90_报告表格名称链接与冻结列_交付说明.md`
- 核心：按你确认的「两个表格都要」：网页扫描结果表与 Excel 汇总报告同步改造，展示口径一致。 导航/鉴权参数nav_key/nav_idx/at原样保留，跨标签导航与鉴权不破坏；详情页只读 stock 参数，附带的 _n 被忽略。
- 结构：做了什么 / 关键设计决策 / 验证 / 线上已执行 / 公网链接（部署后可选）

#### W92 · W92 技术文档：展示层「大盘指数 / 行业板块」补齐
- 产物：`W92_技术文档_展示层指数与板块补齐.md`
- 核心：W84 起「各大指数」、W85/W86 起「行业板块」都已实现完整研判，W89 又把全量扫描重构成「大盘 → 板块 → 个股 → 组合」四阶段流式落盘。但展示层长期只覆盖「个股结果表」一条链路：
- 结构：1. 问题域 / 2. 关键决策 / 3. 改动文件 / 4. 兼容性矩阵 / 5. 失败降级 / 6. 验证记录与上线状态

#### W92 · W92 交付说明：网页 / Excel 补齐「大盘指数」与「行业板块」分析
- 产物：`W92_网页与Excel补齐大盘指数与板块分析_交付说明.md`
- 核心：- 新增 index_payloadsrows：把 _index_result 包装行解包成 analyze_major_indexes 裸 dict；裸 dict 原样保留。消除「有指数行但整表空值」。 - 把「各大指数」「行业板块」两个 sheet 的写入逻辑抽成 _fill_index_sheetws, ... / _fill_sector_sheetws, ...ws 级，不负责开关工作簿，_append__sheetpath 保留为落盘 wrapper。
- 结构：一、你反馈的两个现象 / 二、诊断：数据没丢，丢的是展示链路 / 三、修复内容（纯展示层） / 四、架构约束（明确没动什么） / 五、验证与当前状态 / 六、使用说明

#### W94 · W94 交付说明：B 三振诊断面板 + D 历史回放（`--as-of`）
- 产物：`W94_三振诊断面板与历史回放_交付说明.md`
- 核心：你强调「注意发帖时间，1/14 和 10/23 都是三振」，并用 core 权威函数对真实历史 K 线做了对拍，推翻了我上一轮的核心断言。我已在 2026-11-14_真三振长期为空_定位分析.md 顶部加勘误：
- 结构：一、你这条消息带来的关键修正 / 二、B：「为什么没有三振」六门闩诊断面板 / 三、D：`--as-of YYYY-MM-D / 四、两个金标日真实回放自证（只读、小池、不写 / 五、验证汇总 / 六、改动文件

#### W95 · W95 交付说明：执行 1 2 3 4 + 提交并推送
- 产物：`W95_三振口径四项执行与提交推送_交付说明.md`
- 核心：按你一贯的「参数化、默认不变、可一键还原、金标对拍」偏好落地：生产默认写死 hard，与 W71/W72/W94 逐字段一致；放宽必须显式开启，非法值保守回退 hard。
- 结构：一、四项执行结果总览 / 二、①「大盘非高位」门闩三态 / 三、② `yearline` / `ma`  / 四、③ 回放展示层历史化（做实，不只是标注） / 五、④ 全市场 `2026-01-14` a / 五之二、全量扫描为什么会「把服务器跑失联」 / 六、验证矩阵 / 七、边界与后续（诚实标注） / 八、提交、推送与生产验证

#### W98 · W98 · Excel 报告随扫描同步生成
- 产物：`W98_Excel报告随扫描同步生成_交付说明.md`
- 核心：诉求：Excel 报告同步生成，不要等下载时再补齐生成用户重复强调两遍
- 结构：一、问题定位：两条扫描链路行为不一致 / 二、改造方案（零 schema 改动） / 三、端到端验证 / 四、效果与边界 / 五、提交与上线

#### W99 · W99 · Web 扫描页「仅大盘不匹配」个股筛选
- 产物：`W99_仅大盘不匹配个股筛选_交付说明.md`
- 核心：用户提出：三振分析要能查询只有大盘不匹配的个股。经确认，口径取「两种都算」：
- 结构：一、需求与口径 / 二、实现（纯展示层，零信号回归） / 三、验证 / 四、边界与说明 / 五、提交与上线

#### W102 · 增加 30 分钟 K 线 + 30/60 分钟 MACD 状态的存储扩容估算
- 产物：`W102_分钟K线与MACD存储扩容估算.md`
- 核心：核心逻辑：保留期不是拍脑袋定的，而是由「最长周期60minMACD 需要多少根 K 线」反推出来的。MACD12,26,9 稳定约需 80 根；60min 每天 4 根 → 20 个交易日。所以 20 天是精确下限，不是保守值。
- 结构：一、结论速览 / 二、为什么是 20 天：MACD 预热根数推 / 三、实测基础参数（生产库真实值） / 四、容量计算（重算） / 五、落地要点 / 六、一句话总结

#### W117 · W117 交付说明：日报从 9分19秒 压到 4分19秒（达成 <5 分钟）
- 产物：`W117_日报压缩到5分钟内_交付说明.md`
- 核心：W116 后剩余两大头：换手率回算 3.3 分钟、scan 的 auto_sync 检查 37 秒。分层计时O2 生产库，daily 表 555 万行 / 2.1G发现真凶：
- 结构：一、目标与结论 / 二、瓶颈定位：全是 SQLite 全表扫描 / 三、优化方案（零语义改动） / 四、实测效果 / 五、测试与提交 / 六、注意与遗留

#### W119 · W119 交付说明：全市场扫描页「扫描任务详情链接 + Excel 报告」
- 产物：`W119_扫描任务详情链接与Excel报告_交付说明.md`
- 核心：用户要求：czsc_mi 全市场扫描页的扫描任务详情不在当前页加载，改为提供详情链接新标签页打开和 Excel 报告每行直接下载。
- 结构：一、需求 / 二、方案 / 三、改动文件 / 四、访问方式 / 五、验证结果 / 六、遗留与说明

#### W121 · W121 交付说明：扫描/日报完成飞书通知（报告详情链接 + Excel 文档）
- 产物：`W121_扫描完成飞书通知_详情链接与Excel文档_交付说明.md`
- 核心：- 用户要求：czsc_mi 后台扫描任务完成后，飞书通知带上「报告详情链接」和「Excel 报告」。
- 结构：一、需求 / 二、关键技术约束（必读） / 三、改动内容 / 四、通知效果 / 五、验证结果 / 六、待用户提供（唯一前置依赖） / 七、备份与说明

#### W122 · W122 交付说明：飞书通知的 Excel 报告改为 O2 直连下载链接
- 产物：`W122_报告改O2直链下载_交付说明.md`
- 核心：把 W121 里「需要飞书自建应用凭证才能发 Excel 文件」的方案，改为 O2 nginx 静态直链下载。飞书通知里的 Excel 现在是一条 https://.../reports/...xlsx 直链，点开即下载，不再依赖任何飞书 app 凭证，日报和后台扫描两类通知都已生效。
- 结构：一句话结论 / 为什么改 / 链路与 URL 形态 / 改动清单 / 验证结果 / 回滚 / 备注

#### W125 · W125 自选股仅显示 6 个 + 扫描进度卡 0/0 修复交付说明
- 产物：`W125_自选股仅6个与扫描卡0-0_修复交付说明.md`
- 核心：cmd = shutil.which"systemd-run", "--user", ..., f"--setenv=MYSTERY_DB_PATH={db_path}",
- 结构：一、现象 / 二、根因（两条独立问题，均为 W123 分离 / 三、修复内容 / 四、验证结果 / 五、注意事项 / 遗留

#### W128 · W128 飞书通知/Excel 下载、时区、Web 性能 三项修复
- 产物：`W128_通知Excel时区与Web性能_修复交付说明.md`
- 核心：## 问题一：晚上的自选后台扫描没有飞书通知，也没有 Excel 下载
- 结构：问题一：晚上的自选后台扫描没有飞书通知，也没 / 问题二：czsc_mi 显示时间不是东八区 / 问题三：Web 打开详情和页面还是慢 / 最终服务状态

#### W129 · W129 全市场扫描「600 秒无进度判定中断」防误判 + 独立看门狗
- 产物：`W129_全市场扫描超时判定防误判与独立看门狗_交付说明.md`
- 核心：WHERE status='running' AND updated_at < ? AND NOT total > 0 AND done >= total   -- W129 新增
- 结构：一、核查结论 / 二、修复内容 / 三、验证结果 / 四、行为说明 / 五、回滚

#### W132 · W132 交付说明：O1 端口清单 + SSH 新增 1122 端口
- 产物：`W132_O1端口清单与SSH改1122_交付说明.md`
- 核心：### 2.2 frps 映射端口来自 zz，非 O1 本机进程
- 结构：一、结论速览 / 二、O1 当前端口清单 / 三、SSH 端口修改方法（含本次踩坑） / 四、备份与回滚 / 五、后续（可选）：确认后关闭 22，只留 1 / 六、连接命令（现在即可用）

#### W133 · W133 交付说明：zz 服务器 SSH 增加 10022 端口
- 产物：`W133_zz_SSH增加10022端口_交付说明.md`
- 核心：- O1:10022 映射到的是 zz:22，不是 zz:10022。本次在 zz 本机开 10022，不会改变现有 frp 隧道行为隧道仍打到 zz:22。
- 结构：一、结论速览 / 二、⚠️ 重要：两个"10022"不是一回事 / 三、配置方法（与 O1 的 1122 方案一 / 四、验证结果 / 五、备份与回滚 / 六、连接命令

#### W139 · W139 交付说明：飞书通知带服务器名 + 个股详情/扫描结果增加 5 周线与 MACD 状态
- 产物：`W139_飞书通知带服务器名与个股详情5周线MACD状态_交付说明.md`
- 核心：服务器名配置写入各机 .stockrc，web/cron 进程都能读到：
- 结构：一、需求 / 二、实现方案 / 三、改动文件（6 个，zz 真相源 comm / 四、部署与验证 / 五、注意事项

#### W143 · W143：最近扫描任务合并到「后台任务台账」表格 — 交付说明
- 产物：`W143_最近扫描任务合并到后台任务台账_交付说明.md`
- 核心：用户反馈"自选完成后找不到详情/报告入口"，根因就是这两个表分开：在台账看到任务跑完，却要点到另一个表才能看结果、下报告。本次把两者合并为一张统一台账表格。
- 结构：一、需求与背景 / 二、改动方案 / 三、验证结果 / 四、提交与部署 / 五、用户侧效果

#### W159 · W159 交付说明：ALT 后台扫描报告详情「5周线 / MACD30 / MACD60」全空修复
- 产物：`W159_ALT报告详情5周线MACD空白_修复交付说明.md`
- 核心：_SLIM_SCALARS = ..., "high_120", "above_5w"          # 新增标量 _SLIM_OBJECTS = ..., "index_analysis", "macd"         # 新增对象
- 结构：一、现象 / 二、定位结论（根因不在数据，也不在代码版本） / 三、修复内容（`mystery/servic / 四、验证结果 / 五、分发与重启 / 六、用户侧确认

#### W160 · W160 交付说明：观测条件「手动检测」恒报「无K线数据」修复
- 产物：`W160_观测条件手动检测无K线_修复交付说明.md`
- 核心：ALT 观测条件页面点「运行观测检测」，条件摘要显示「无K线数据」，所有规则都未成立。用户质疑：今日最新 K 线明明已获取过，不该报无数据，更不该等定时同步。
- 结构：一、现象 / 二、根因（用户判断正确：数据在库，是读取错了 / 三、修复（`mystery/services / 四、验证结果 / 五、分发与重启

#### W163 · W163 ALT 大盘指数与板块日期陈旧——修复交付说明
- 产物：`W163_ALT大盘板块日期陈旧_修复交付说明.md`
- 核心：### 1. 数据层：ALT 缺 fuyao API key主因
- 结构：问题 / 根因（两层） / 修复 / 验证 / 持久性确认 / 请用户确认

#### W168 · W168 O3 板块钻取/详情报告空数据——修复交付说明
- 产物：`W168_O3板块钻取与报告详情空数据_修复交付说明.md`
- 核心：O3 部署时只灌入了日线 K 线stock_kline_data 918 万行，但四张元数据表从未初始化，全为 0 行：
- 结构：一、问题 / 二、根因 / 三、关于"为什么先从 O2 迁移"（重要） / 四、修复措施 / 五、验证（端到端） / 六、请用户确认 / 七、后续说明

#### W169 · W169 O3 扫描通知链接错误指向 O2——修复交付说明
- 产物：`W169_O3扫描通知链接错误指向O2_修复交付说明.md`
- 核心：🔗 扫描记录：https://o2.zzhappyxiaowu.dpdns.org:18601/     ← 错误：O2 地址
- 结构：一、问题 / 二、根因 / 三、修复 / 四、验证（端到端） / 五、共性说明与建议 / 六、请用户确认

#### W171 · W171 O3 分钟 K 线初始化（条件检测显示缺少 K 线）修复交付说明
- 产物：`W171_O3分钟K线初始化_条件检测缺少K线_修复交付说明.md`
- 核心：- 涉及规则：船舶 sh600150周线 MACD 金叉、许继电气 000400.SZ生命线 MA20 / 60 分钟金叉 / 30 分钟死叉。
- 结构：一、问题现象 / 二、根因 / 三、修复动作 / 四、验证结果（全部通过） / 五、为何不再复发 / 六、说明

#### W175 · W175 板块钻取成分股「自动获取」交付说明
- 产物：`W175_板块成分股自动同步_交付说明.md`
- 核心：用户要求：应该自动去获取，不再让用户手动敲同步命令。
- 结构：一、需求 / 二、根因与方案 / 三、验证 / 四、四机部署（统一） / 五、源码提交 / 六、行为说明

#### W178 · W178 · 250 日线主升浪战法 · 历史回测报告
- 产物：`W178_250日线主升浪_回测报告.md`
- 核心：穿即买优于回踩买：等待回踩确认虽降低最大回撤-3.69% vs -4.38%，但错过部分强势股直接拉升，整体收益更低。
- 结构：一、总览（默认参数） / 二、大盘环境分组（穿即买，核心发现） / 三、参数敏感性（300 只样本，候选数） / 四、分层过滤实验（800 只样本） / 五、按信号年份（仅穿250，800 只样本， / 六、结论与建议

#### W178 · W178_250日线主升浪_回测结果.json
- 产物：`W178_250日线主升浪_回测结果.json`
- 核心：附件产物：W178_250日线主升浪_回测结果.json（二进制/预览/数据文件，作为规格基准或视觉参照保留）
- 结构：（JSON 附件产物，内容详见文件）

#### W178 · W178 · 250 日线主升浪战法落地交付说明
- 产物：`W178_250日线主升浪战法_交付说明.md`
- 核心：## 二、战法实现core/yearline_wave.py，701 行纯规则零 IO
- 结构：一、你确认的口径（全部落实） / 二、战法实现（core/yearline_w / 三、历史回测结论（务必先读） / 四、改动清单（14 文件） / 五、部署与验证 / 六、使用方式 / 七、风险提示

#### W182 · W182 · O3 扫描报告大盘指数数据陈旧（25 日应为 26 日）—— 修复交付说明
- 产物：`W182_O3大盘指数数据陈旧_修复交付说明.md`
- 核心：已修复：O3 8 只宽基指数全部刷新到 2026-11-26，报告详情实时指数择优结果均为 26 日；并新增每日定时同步，避免再停更。同一根因影响 O2/ALT/zz，一并修复。
- 结构：一、结论 / 二、根因（两层） / 三、修复 / 四、验证 / 五、说明与备份

#### W183 · W183 扫描前统一预检并同步指数/板块 · 交付说明
- 产物：`W183_扫描前统一同步指数与板块_交付说明.md`
- 核心：批量扫描时，指数与板块的「最新度检查 + 降级同步」原先散落在每个 worker 首次取数时：
- 结构：一、需求与背景 / 二、改动内容 / 三、验证结果 / 四、部署与提交 / 五、与 W182 的关系

#### W186 · W186 扫描报告详情 PE/PB 为空 · 交付说明
- 产物：`W186_扫描报告PEPB为空_交付说明.md`
- 核心：用户反馈：扫描报告详情中的 PE/PB 依然为空。此前多次改动只动了展示层
- 结构：一、问题 / 二、根因（三层叠加） / 三、改动清单（`4c8f80f..01c7e / 四、验证 / 五、部署 / 六、后续说明

#### W188 · W188 扫描报告详情空字段根治 + 战法结论速览列 + Web 表头筛选 交付说明
- 产物：`W188_扫描详情空字段_战法结论速览列_表头筛选_交付说明.md`
- 核心：Web _scan_table_data 与 Excel _build_buffer 的「所属板块/所属自选板块」列都从
- 结构：一、需求 / 二、根因定位（三处独立根因） / 三、改动清单 / 四、验证结果 / 五、部署与提交 / 六、用户侧确认 / 七、注意事项

#### W189 · W189 交付说明：全量排序、Excel 下载增强、中国移动真三振问题说明
- 产物：`W189_全量排序_Excel下载增强_中国移动三振说明.md`
- 核心：## 一、排序只对当前 200 条生效 → 已修复新增全量排序控件
- 结构：一、排序只对当前 200 条生效 → 已修复 / 二、Excel⬇ 点击无响应 → 已增强（服 / 三、中国移动大跌，为什么还被三振选出？——  / 四、部署与验证汇总

#### W190 · W190 交付说明：扫描财务批量预取治本 + 数据维护页 + 后台任务终止
- 产物：`W190_扫描提速治本_数据维护页_任务终止_交付说明.md`
- 核心：- 部署：O3 / O2 / ZZ 三机md5 全部一致，Web 已重启健康
- 结构：一、先做的事：暂停本次扫描任务 ✅ / 二、治本：扫描慢 40 分钟的根因与修复 / 三、新页面：数据维护（sidebar 导航「 / 四、测试与验证 / 五、使用提示

#### W193 · W193 三振新增「除大盘外全满足」筛选 — 交付说明
- 产物：`W193_三振除大盘外全满足筛选_交付说明.md`
- 核心：六门闩中"大盘"占两道大盘向上 market_up、大盘非高位 market_not_high，其余四道是评分达标、资金活跃、行业向上、个股严格腿。
- 结构：一、口径（用户拍板） / 二、改动内容 / 三、验证结果 / 四、部署状态 / 五、注意事项

#### — · czsc_mi 2026-11-11 全量扫描失败 · 定位分析
- 产物：`2026-11-11_全量扫描失败_定位分析.md`
- 核心：- 只读查询了 bg_task_log / scan_jobs / scan_results、systemd 单元、crontab、进程树、内存与负载、runtime_settings / wave3_scan.py / scan.py / components.py / bg_task_log.py 源码、syslog 的 OOM 记录。 - 未修改：任何配置文件、scan_wave3_override.json、数据库、代码、Web 服务。
- 结构：一、结论（一句话） / 二、台账事实（生产库 `mystery_ca / 三、根因链条（四层，逐层有实锤） / 四、为什么两次都停在 ~3500 / 五、修复方向（**本轮未执行**，按你的取舍 / 六、取证命令（可复核） / 七、本轮做了什么 / 没做什么

#### — · 复核：11-11 全量扫描失败 + 11-12 22:46 服务器入口全部失联
- 产物：`2026-11-12_复核_11月11日全量扫描失败与服务器失联.md`
- 核心：不是崩溃，是「收尾·三浪主升评估」阶段被拖死，成果一行未落库。
- 结构：一、11-11 失败的结论（不变，已定位） / 二、本轮新发现：**服务器所有 TCP 入口 / 三、应急恢复命令（需在**本机控制台 / 带 / 四、两个方案的取舍 / 五、本轮做了 / 没做

#### — · 2026-11-13 「全部扫描任务失败」诊断与处置
- 产物：`2026-11-13_扫描失败诊断与处置.md`
- 核心：不是扫描崩溃，也没有 OOM。 你今天看到的"失败"是两件事叠加：
- 结构：结论先讲 / 证据 / 已处置 / 如何避免再"撞车" / 备注

#### — · 真三振「一直没有」定位分析（含 2026-10-23 报告核对）
- 产物：`2026-11-14_真三振长期为空_定位分析.md`
- 核心：不是 bug，也不是「最近才没有」：真三振true_resonance在生产库历史上一共 1 次都没有触发过全库 true_resonance=1 共 0 行。 原因不是评分不够，而是六道硬门闩里有一道叫 「大盘向上」，它要求 all 全部成立；而 2026-10-23 至今，8 大指数全线运行在 MA20 / MA60 / 年线 MA250 之下，大盘腿恒为「向下 + 低位」。这道门闩恒为 False，把阈值从 80 降到 70、甚至降到 50 都无法放行。
- 结构：一、一句话结论（原始，已被上方勘误取代） / 二、决定性证据（真实生产数据） / 三、为什么「一直没有」是正确的 / 四、关于「回测 2026-10-23 那天有 / 五、可选方向（本次均未执行，等你拍板） / 六、附：本次未动的东西

#### — · 250 日线主升浪战法在 czsc_mi 的落地分析
- 产物：`250日线主升浪战法_czsc_mi实现分析.md`
- 核心：两份文档描述的是同一套战法：以 250 日线年线为趋势边界，在底部结构走完后捕捉启动段。核心口诀平·粘·翘·穿·踩·涨，四个前置条件，五个阶段。
- 结构：一、战法的可执行化拆解 / 二、czsc_mi 现状对照 / 三、推荐实现方案 / 四、数据可行性与缺口 / 五、待确认的口径（需你拍板后我才能动手） / 六、风险与工作量估计 / 七、结论

#### — · czsc_mi 待优化项分析
- 产物：`czsc_mi_待优化项分析.md`
- 核心：## 一、文档化 BacklogDESIGN_DOCUMENT 中的挂账/未动项
- 结构：一、文档化 Backlog（DESIGN_D / 二、最新鲜的待优化项：11/03 新功能（主 / 三、跨模块代码卫生（长期债，非 W-back / 四、持续标定类（数据/阈值优化，常态化待办） / 五、优先级建议 / 附：验证命令（已执行）

#### — · czsc_mi 按每日 K 线分库供 GitHub Actions 分析 · 方案评估
- 产物：`czsc_mi_按每日K线分库供GitHubAction分析_方案评估.md`
- 核心：一句话：分片方式错了，数据源没解决。建议改为“按股票代码分片并行 + 按年压缩快照托管 Release + 本机仅每日导出当日增量约 119 KB推送”，把全量计算搬上云，采数留在本地。
- 结构：一、结论摘要（TL;DR） / 二、现状盘点（生产库实测，非估算） / 三、三个硬约束（方案的真正边界） / 四、“按每日 K 线分库”方案逐条评估 / 五、推荐方案：分层混合（E + D + 路线 / 六、额度与成本测算（参考） / 七、风险与待拍板决策点 / 八、最终建议

#### — · 三振（true_resonance）实现审计报告
- 产物：`三振实现审计报告.md`
- 核心：- 合理之处：分层清晰core 纯规则零 IO、无未来函数、除零/异常/缺数据降级保守、一票否决不被复活、行业腿数据源可靠、落库与展示口径一致。 - 主要问题："真三振"在生产历史中一次都没有触发过0 条，且单元测试只有 False 断言、正例零覆盖；另有 1 个契约矛盾、1 个数据一致性分裂、若干口径不一致。
- 结构：一、总体结论 / 二、实现链路与口径对照 / 三、确认合理 / 准确的部分 / 四、问题清单（按严重程度） / 五、真实数据佐证（生产库 job#94，16 / 六、改进建议（按优先级，**本次未实施**） / 七、复现方式

#### — · 扫描失败定位分析 + 系统优化交付报告
- 产物：`扫描失败定位与系统优化_交付报告.md`
- 核心：这次「全量扫描」并没跑完就随 Web 进程一起被杀，结果一行都没落库。 根因是：后台全量扫描跑在 Streamlit Web 进程的 daemon 线程里，而 11-11 00:05:55 Web 服务被重启PID 306468 → 378613，线程随进程一同消亡；叠加当时的并发拒绝与 600 秒僵尸判定，最终台账被打成 interrupted。
- 结构：一、全量扫描失败定位分析（只读，未改代码） / 二、4 项变更执行结果 / 三、总体收益与验收 / 四、仍需你决策 / 待办（本轮未执行，避免越 / 五、回滚速查

#### — · 生产环境 4 项待办 · 可执行命令清单
- 产物：`生产环境待办_可执行命令清单.md`
- 核心：## 1. 治本 MariaDB —— 你刚遇到的 FATAL ERROR: Upgrade failed
- 结构：0. 执行前必读（当前实时状态） / 1. 治本 MariaDB —— 你刚遇到的 / 2. Hermes 立即 stop（释放约  / 3. 全量扫描健壮性 —— 重大发现：**不 / 4. 服务器报告里其余项 / 5. 一键验收（全部做完后） / 6. 可代跑说明

#### — · 自选股云端 API 同步方案调研
- 产物：`自选股云端API同步方案调研.md`
- 核心：按你的两个硬标准筛选：① 自选数据在账号云端App/网页改动即同步；② 有 HTTP API 读取，无需读本地文件。 推荐顺序：同花顺云端自选首选，账号现成→ 东方财富妙想 apikey最稳，要申请→ 雪球兜底，读可用。
- 结构：一、结论速览 / 二、各平台详解 / 三、对 czsc_mi 的落地建议 / 四、风险提示 / 五、实测：当前生产环境能否读到同花顺自选？（

## 十五、通知 / 定时任务 / 自选股 / 观测条件（33 份）

#### W101 · W101 历史数据定时清理能力 · 交付说明
- 产物：`W101_历史数据定时清理能力_交付说明.md`
- 核心：新增 czsc-mi cleanup 命令 + mystery/services/retention.py 服务模块，统一清理四类历史数据，并接入每日一条龙 daily_pipeline.sh 自动运行。 - 回放 job 按天数清理非永久豁免—— 但默认 180 天保留期远宽于普通 30 天，1/14 回放started_at=11/14不会被立刻删，到 2026-05 后才过期
- 结构：一、做了什么 / 二、安全设计（不可协商） / 三、可配置项（env / CLI 参数） / 四、验证结果 / 五、改动文件清单 / 六、风险与回滚

#### W103 · W103 · 自选股 30/60 分钟 MACD 金叉死叉监控
- 产物：`W103_自选股分钟MACD监控_交付说明.md`
- 核心：= hermes send 命令：无需 LLM、无需运行 gateway 服务W96 禁用的是吃内存的 gateway 进程，与 send 无关，从脚本直推已配置的飞书平台。实测 sent、飞书收到。目标为飞书 DMfeishu:oc_76e8dd2b...。
- 结构：一、交付内容（5项需求全部落地） / 二、关键技术决策与实测发现 / 三、MACD 判据 / 四、验证结果 / 五、运维命令 / 六、回滚 / 七、注意点

#### W109 · W109 · O2 鉴权查看/双层加固、自选股列表化、Web 定时任务、一键启停与 zz 全停（v0.10.64）
- 产物：`W109_O2鉴权加固_自选股列表化_定时任务_一键启停_交付说明.md`
- 核心：O2 公网入口：http://o2.zzhappyxiaowu.dpdns.org:18601先过 nginx 密码，再过应用登录页。
- 结构：一、O2 网站鉴权现状（查看结果 + 加固） / 二、自选股 Web 改列表展示（首列名称 + / 三、Web 端定时任务配置 + O2 启用全 / 四、一键启停脚本 + zz 全部停止 / 五、重要影响提醒（zz 全停的连锁）

#### W111 · W111 · 修复 O2 飞书通知中断（venv 路径智能探测，v0.10.66）
- 产物：`W111_O2飞书通知中断修复_交付说明.md`
- 核心：O2 分钟 MACD 脚本从 10:31 第一次运行起就一直失败，从未成功通知过：
- 结构：一、现象 / 二、根因（日志实证） / 三、修复 / 四、验证 / 五、当前 O2 全栈（通知已恢复）

#### W112 · W112 — 自选股导入/导出 + 从 zz 同步 249 只到 O2
- 产物：`W112_自选股导入导出与zz同步O2_交付说明.md`
- 核心：### 核心服务 watchlist.py 新增两个函数
- 结构：一、需求 / 二、架构摸底 / 三、实现的导入导出功能 / 四、zz → O2 同步结果 / 五、测试 / 六、部署状态 / 七、使用方式

#### W113 · W113 交付说明：持仓标记 + 券商格式导入导出 + 飞书分组通知
- 产物：`W113_持仓标记_券商格式_飞书分组通知_交付说明.md`
- 核心：- 数据模型：每条自选新增 held 布尔字段，旧数据缺字段默认 False，向后兼容。
- 结构：一、需求与决策 / 二、三块功能 / 三、验证结果 / 四、使用方式 / 五、改动文件

#### W115 · W115 交付说明：根治 O2 数据源，日报从 2h37m 降到约 20 分钟
- 产物：`W115_O2数据源根治_日报提速交付说明.md`
- 核心：2026-11-20 日报 18:00 启动、20:37 才发飞书2h37m。飞书本身没有延迟，是管线本身跑了 2.5 小时。根因是 O2 瘦身部署缺失三件数据源组件，导致每只票走「DuckDB无数据 → ths_official找不到SDK → tdx_api」三级在线降级链：
- 结构：一、问题回顾（为什么 20:30 才收到飞书 / 二、修复措施（全部在 O2 完成并验证） / 三、连带发现并修复的两个瓶颈 / 四、实测效果（关键指标） / 五、代码提交（O1 主仓库，均已推送） / 六、运维要点 / 七、如需进一步提速到 10 分钟内（可选）

#### W136 · W136 alt 自选股修正与定时任务核查（2026-11-23）
- 产物：`W136_alt自选股修正与定时任务核查_交付说明.md`
- 核心：ssh ... "/opt/stock/venv/bin/python -c \"import json;printlenjson.loadopen'/opt/stock/czsc_mi/data/watchlist.json'\"" ssh ... "tail -5 /opt/stock/czsc_mi/logs/minute_macd_watch.log"
- 结构：一、自选股数量：alt 249 → 已修正为 / 二、定时任务：确实在执行，不是没跑 / 三、附带发现：MACD 从 14:01 起拉 / 四、本次改动清单

#### W137 · W137 清理 DB 自选股死表 + 代码提交推送（2026-11-23）
- 产物：`W137_清理DB自选股死表与代码提交推送_交付说明.md`
- 核心：用户发现 alt 自选股数量不对应为 251，核查中确认：
- 结构：一、背景与结论 / 二、删除操作（三台） / 三、删表后功能验证 / 四、代码提交与推送 / 五、本次未做

#### W140 · W140 — 四机代码统一（以各机最新实现合并）+ 提交远端 + 后台任务/通知修复
- 产物：`W140_四机代码同步O1最新实现并提交远端_交付说明.md`
- 核心：四机部署路径各不相同，且只有 zz 是 git 仓库真相源，O1/O2/alt 都是无 .git 的部署目录：
- 结构：一、用户诉求 / 二、调查结论：四机代码确实不一致 / 三、执行动作 / 四、验证结果 / 五、遗留问题（新发现，未在此次处理） / 六、相关文件 / 提交

#### W141 · W141 交付说明：gcloud 节点入 zz 订阅 + alt 通知链接改回自身地址
- 产物：`W141_gcloud入订阅与alt通知链接修正_交付说明.md`
- 核心：处理时间：2026-11-23 22:17–22:50 GMT+8
- 结构：一、问题 1：zz 订阅里没有 gcloud / 二、问题 2：alt 飞书通知的链接指向 O / 三、变更清单 / 四、待用户处理 / 后续

#### W145 · W145 — mi_fav 自选股每小时定时更新并提交同步
- 产物：`W145_mi_fav自选股每小时定时同步_交付说明.md`
- 核心：clone: /home/ubuntu/mi_fav  ──git pull --rebase──► 远端 main
- 结构：一、需求与决策 / 二、部署架构 / 三、落地清单（均在 O1） / 四、验证结果 / 五、运行后效果 / 六、注意 / 后续

#### W146 · W146 — MACD 时点增补 / 定时任务核查 / czsc_mi 集成配置驱动的 mi_fav 同步
- 产物：`W146_MACD时点增补_定时任务核查_czsc_mi集成配置驱动同步_交付说明.md`
- 核心：## 一、需求1 — MACD 定时任务核查 + 增加 11:31 / 14:45 检测
- 结构：一、需求1 — MACD 定时任务核查 +  / 二、需求2 — ALT 定时任务核查 / 三、需求3 — czsc_mi 集成配置驱动 / 四、关于后台任务台账表格（追问确认）

#### W148 · W148：ALT 的 MACD 飞书通知修复 + 自选股改为各实例各自维护
- 产物：`W148_ALT通知根因修复_自选股各实例各自维护_交付说明.md`
- 核心：## 需求 1：飞书一直收不到 ALT 的 MACD 通知 / 11:31 没收到
- 结构：需求 1：飞书一直收不到 ALT 的 MAC / 需求 2：自选股各部署实例各自维护，在配置中 / 用户侧说明

#### W149 · W149：自选股修改后立即推送 git 远端 + 定时从服务器同步
- 产物：`W149_自选股改后立即推送git_定时同步_交付说明.md`
- 核心：现有 mifav-sync 引擎本就具备 pull --rebase + push 与全部配置项、每小时 cron 也在，
- 结构：需求（用户确认口径） / 实现 / 验证结果 / 用户侧说明

#### W150 · W150：O2/ALT MACD 通知内容不一致——根因修复与数据对齐
- 产物：`W150_MACD通知不一致根因修复_数据对齐_交付说明.md`
- 核心：同一时间如 11-24 14:01，O2 与 ALT 收到的 MACD 飞书通知内容不同：
- 结构：一、用户反馈 / 二、根因（三层） / 三、修复（代码，zz 真相源 → O2/AL / 四、数据对齐（本次执行） / 五、验证结果 / 六、附带发现与建议 / 七、涉及文件

#### W156 · W156 个股评论 + 定制观测条件 交付说明
- 产物：`W156_个股评论与定制观测条件_交付说明.md`
- 核心：- mystery/store/migrations/008_watch_conditions.sql —— 3 张表stock_comment / watch_rule / watch_condition
- 结构：一、需求 → 实现对照 / 二、文件清单 / 三、指标口径 / 四、使用方式 / 五、验证结果 / 六、迁移与兼容性 / 七、待确认

#### W158 · W158 观测条件股票输入改为拼音联想选择器 交付说明
- 产物：`W158_观测条件股票输入改为拼音联想选择器_交付说明.md`
- 核心：已完成。观测条件页的股票代码输入从纯手输 text_input 改为和添加自选股完全相同的全市场 selectbox，支持：
- 结构：1. 结论 / 2. 改动内容 / 3. 验证结果 / 4. 部署动作 / 5. 使用说明

#### W161 · W161 交付说明：观测条件纳入 mi_fav Git 同步（GitHub 可见可追溯）
- 产物：`W161_观测条件纳入Git同步_交付说明.md`
- 核心：## 二、方案完全复用 W146/W148/W149 自选股同步机制，零新增基建
- 结构：一、诉求 / 二、方案（完全复用 W146/W148/W1 / 三、改动内容 / 四、验证结果 / 五、关键说明 / 六、分发

#### W164 · W164 交付说明：ALT 观测条件通知未收到 —— 根因定位 + 按周期分频心跳
- 产物：`W164_观测条件通知未收到_周期分频心跳修复_交付说明.md`
- 核心：「ALT 的观测条件通知怎么没有收到」。进一步要求：按每个条件的周期分别检测，统一心跳；必须在对应周期的 K 线收完后才触发——30 分钟在盘中第 01/31 分钟、日 K 每个交易日收盘后、周 K 每周五收盘后；并先手动验证一次通知链路。
- 结构：一、用户诉求 / 二、根因（三条叠加，通知链路本身是好的） / 三、手动验证（已执行） / 四、改动方案（W164） / 五、部署与验证 / 六、运维说明 / 七、当前状态小结

#### W170 · W170 从 ALT 同步自选股与观测条件到 O3——交付说明
- 产物：`W170_从ALT同步自选股与观测条件到O3_交付说明.md`
- 核心：把 ALT 的自选股251 只与观测条件2 条规则同步到 O3。
- 结构：一、需求 / 二、前置架构确认 / 三、执行步骤 / 四、验证（端到端，页面读取口径） / 五、备注 / 六、请用户确认

#### W172 · W172 O3 MACD 盘中飞书通知未收到 — 修复交付说明
- 产物：`W172_O3MACD盘中飞书通知未收到_修复交付说明.md`
- 核心：- O3 盘中未收到 MACD 金叉/死叉飞书通知O2 正常。
- 结构：一、问题现象 / 二、根因（两个叠加） / 三、修复动作 / 四、验证结果（全部通过） / 五、说明

#### W173 · W173 BAR_LIMIT→500 + 收盘统一 rebuild + 统一 prune 下限 交付说明
- 产物：`W173_MIN30提到500_收盘统一rebuild_统一prune下限_交付说明.md`
- 核心：承接 W172 三机 MACD 报告不一致问题。理论分析结论：MACD12,26,9 的 60m K 线需 ≥95 根0.1% 精度、理想 125 根0.01%；且必须起点对齐。用户要求：
- 结构：一、需求与背景 / 二、关键约束（诊断发现） / 三、执行内容（四台：O3 / O2 / ZZ / 四、最终状态验证（四台全部通过） / 五、效果与后续 / 六、交付说明

#### W174 · W174 O3 立即 rebuild MACD + 收盘后再 rebuild 交付说明
- 产物：`W174_O3立即rebuild_MACD_收盘再rebuild_交付说明.md`
- 核心：- 登录：ubuntu@o3.zzhappyxiaowu.dpdns.org公钥免密，sudo -n 可用。注：zengjuly 用户无法读取 600 权限的 .stockrc，也不能免密 sudo，故全程用 ubuntu 用户操作。
- 结构：一、需求 / 二、执行方式与口径 / 三、执行结果（立即 rebuild，11:5 / 四、收盘后 rebuild（已就位，自动执行 / 五、注意事项 / 六、结论

#### W176 · W176 分析详情字段补齐 + 观测条件多标的 交付说明
- 产物：`W176_详情页字段补齐_观测条件多标的_交付说明.md`
- 核心：watch_rule.symbol 是单值，一条规则只能绑一个标的。
- 结构：一、需求 / 二、根因定位 / 三、改动内容 / 四、验证 / 五、部署与提交 / 六、回填与缓存最终结果（已完成） / 七、注意事项

#### W177 · W177_Excel报告MACD状态样例.xlsx
- 产物：`W177_Excel报告MACD状态样例.xlsx`
- 核心：附件产物：W177_Excel报告MACD状态样例.xlsx（二进制/预览/数据文件，作为规格基准或视觉参照保留）
- 结构：（XLSX 附件产物，内容详见文件）

#### W177 · W177 Excel 报告个股详情补 MACD 状态 交付说明
- 产物：`W177_Excel报告个股详情MACD状态_交付说明.md`
- 核心：用户反馈：Excel 报告中个股详情没有 MACD 状态。
- 结构：一、需求 / 二、根因定位 / 三、改动内容 / 四、验证结果 / 五、部署与提交 / 六、注意事项

#### W179 · W179 · 关闭 O2 与 ALT 服务器的飞书通知（2026-11-26 23:xx）
- 产物：`W179_关闭O2与ALT飞书通知_交付说明.md`
- 核心：关闭 O2、ALT 两台服务器发出的所有飞书通知；O3、ZZ、O1 不受影响。
- 结构：一、需求 / 二、原理：一处出口，全局停发 / 三、执行动作 / 四、验证结果（均通过） / 五、恢复方法（随时可开） / 六、备注

#### W184 · W184 TCL中环 MACD 假金叉修复 · 交付说明
- 产物：`W184_MACD盘中假金叉修复_交付说明.md`
- 核心：- 向后兼容：死区默认关闭，watch_engine观测条件 MACD和 Excel/WEB 的既有 MACD 展示完全不受影响，只有分钟监控链路显式启用。 - 状态表自洽：粘合帧 continue 跳过 put_state，不覆盖上次有效状态，下次真翻转仍能正确上报。
- 结构：一、问题 / 二、根因（实测确认） / 三、修复内容（用户确认口径：排除未完结 ba / 四、数据修复（四机） / 五、验证 / 六、效果

#### W185 · W185 盘中日K污染根治 · 交付说明
- 产物：`W185_盘中日K污染根治_交付说明.md`
- 核心：结论：常规盘中分析本身只读日K，不写；但存在条件性污染窗口—— 当某票 SQLite 缺最近数据被迫走在线源时，在线源tdx_api 实时 bar / fuyao
- 结构：一、问题与结论 / 二、改动清单 / 三、设计要点 / 四、验证 / 五、部署（已完成 · 2026-11-27  / 六、部署中发现并修复的 bug（W185b 

#### W191 · W191 飞书通知改用三类独立机器人 — 交付说明
- 产物：`W191_飞书通知三类独立机器人_交付说明.md`
- 核心：三个 webhook 均已实测发送成功{"code":0,"msg":"success"}，各群收到一条「W191 渠道验证」测试消息。
- 结构：一、三个独立机器人 / 二、改造前的问题 / 三、实现方案 / 四、验证结果 / 五、部署状态 / 六、注意事项

#### W192 · W192 自选股分级 + 盘中通知五档分组 — 交付说明
- 产物：`W192_自选股分级与盘中通知五档分组_交付说明.md`
- 核心：- 条目新增 priority 字段_norm_priority 仅接受 1/2/3/9，其余回退 9； - 所有条目构造点手工添加、通达信导入/同步、格式导入、持仓标记补齐 priority；
- 结构：一、分档定义 / 二、改造内容 / 三、验证结果 / 四、部署状态 / 五、注意事项

#### — · O2 性能诊断报告：MACD 定时任务 / 服务器 / czsc_mi 浏览器
- 产物：`O2性能诊断报告_MACD定时任务_服务器_Web浏览器_20261122.md`
- 核心：三个问题同根同源：O2 只有 2 vCPU + 951Mi 内存，13:17 前有一个全市场扫描job 125跑了约 3 小时 52 分，把 CPU 占满load 7–9、把内存压进 swap用掉 1.1G，导致 I/O 等待 wa 高达 76–78%、Web 进程一度完全无响应health/首页连续 30s 超时。扫描结束后 Web 立刻恢复health 1.4s、首页 1.0s。MACD 定时任务本身无故障，但存
- 结构：0. 一句话结论 / 1. 自选股 MACD 定时任务性能 / 2. O2 服务器性能 / 3. czsc_mi 浏览器 / Web 性 / 汇总优先级

## 十六、部署 / 服务器 / 网络运维（43 份）

#### W97 · W97 · 消除 `pandas.read_sql_query` 连接类型 UserWarning
- 产物：`W97_消除pandas连接类型警告_交付说明.md`
- 核心：触发：用户贴出 mystery/store/_repos/kline_repo.py:71 的 UserWarning
- 结构：一、现象与根因 / 二、修复方案 / 三、验证结果 / 四、边界与回滚 / 五、与「服务器失联」问题的关系

#### W105 · W105：O2 轻量节点部署 + swap 扩容 + 去 Hermes 内存优化
- 产物：`W105_O2部署与去Hermes内存优化_交付说明.md`
- 核心：回答"分析是否需要大内存"：单只分析是 KB 级数据单票 K 线用完即弃，内存可忽略；全量扫描在 W89 优化后 MemoryMax=900M 可跑完。O2 的真正约束不是"分析耗内存"，而是 951Mi 无法同时容纳 Web700M + 全量扫描900M——两者必须错峰。
- 结构：一、目标 / 二、O2 部署结果（全部就绪） / 三、swap 与内存优化（针对 951Mi） / 四、去 Hermes 改造（v0.10.61 / 五、待确认事项 / 六、关键路径速查

#### W107 · W107 · O2 服务消失根因修复 + 公网鉴权 + 安装脚本补强（v0.10.63）
- 产物：`W107_O2鉴权与安装脚本补强_交付说明.md`
- 核心：不是 OOM，是 linger 未开启。 journal 显示 systemd18638 → systemd19034 → systemd19521…：
- 结构：一、O2 "访问一下就打不开" 根因（已根治 / 二、公网访问加鉴权（nginx Basic  / 三、一键安装脚本补强（install_czs / 四、提交 / 五、遗留提醒

#### W110 · W110 · O2 tdx 数据环境落地 + 网站鉴权与 zz 对齐（v0.10.65）
- 产物：`W110_O2_tdx环境与鉴权对齐_交付说明.md`
- 核心：根因：O2 是双层鉴权——外层 nginx Basic Auth账号 czscmi+ 内层应用登录门账号 zeng。你用 zz 的习惯zeng + 密码登录时先被 nginx 弹窗拦住，凭据对不上导致"无法登录"。
- 结构：一、网站鉴权：无法登录的原因与修复 / 二、O2 tdx 数据环境（已就绪） / 三、一键安装脚本补齐 tdx 环境 / 四、O2 全栈现状

#### W112 · W112 — O2 网站 HTTPS 根治访问问题
- 产物：`W112_O2_HTTPS根治访问_交付说明.md`
- 核心：根因：Chrome 的「HTTPS 优先模式」/ HSTS 缓存把 http:// 自动改写为 https://，而 18601 端口从未配置证书，TLS 握手直接被 nginx 拒绝。网站本身一直是好的。
- 结构：一、问题定位 / 二、一个排查误区（重要） / 三、实施的修复 / 四、验证结果（外部） / 五、一键安装脚本同步 / 六、追加修复：HTTPS 后页面一直加载（W / 七、全部踩坑固化进一键安装脚本 / 八、访问方式更新

#### W114 · W114 交付说明：O2 放行 Webmin 10000 + SSH 访问 + 公钥导出
- 产物：`W114_O2_Webmin放行与公钥导出_交付说明.md`
- 核心：- 地址：https://o2.zzhappyxiaowu.dpdns.org:10000/
- 结构：一、已完成事项 / 二、Webmin 访问信息 / 三、O2 现有 SSH 公钥（可加入 Git / 四、如何加入 GitHub / 五、防火墙规则现状（已持久化）

#### W116 · W116 交付说明：日报从约 20 分钟压到 9 分 19 秒（达成 <10 分钟）
- 产物：`W116_日报提速到10分钟内_交付说明.md`
- 核心：用户选择「提速到 10 分钟内」。本次在不换机型O2 仍是 951M 小内存机、不动财务口径的前提下，通过 4 处代码优化把日报端到端耗时从约 20 分钟降到 9 分 19 秒完整管线实测 RC=0，报告 12:25 落盘。
- 结构：一、目标与结论 / 二、真正的瓶颈定位（和之前判断不同） / 三、四处优化（均在 O1/O2 落地并验证） / 四、实测效果 / 五、测试 / 六、代码提交 / 七、开关与运维 / 八、遗留与说明

#### W118 · W118 交付说明：三机 TLS 证书统一纳管 + 自动续签 + zz 订阅上 HTTPS
- 产物：`W118_三机TLS统一纳管与zz订阅HTTPS_交付说明.md`
- 核心：用户两大需求：① zz 的订阅网址改为 HTTPS；② O1/O2/zz 三台服务器所有涉及签名TLS 证书的服务统一管理、自动续签。
- 结构：一、目标与结论 / 二、三台服务器拓扑 / 三、根因诊断（全局性问题） / 四、实施方案 / 五、最终状态核对 / 六、运维速查 / 七、遗留与说明

#### W120 · W120 缠论定制图提速交付说明
- 产物：`W120_缠论定制图提速_交付说明.md`
- 核心：用真实生产库一只票sh.600519，1100 根日 K对 plot_figure定制图与
- 结构：一、诊断：慢在哪 / 二、改动内容 / 三、验证结果 / 四、部署范围 / 五、访问与说明

#### W122 · W122 交付说明：性能优化改造 + 两项架构分析
- 产物：`W122改造与架构分析_交付说明.md`
- 核心：## 第一部分：已执行的三项性能优化P1 / P2a / P2b
- 结构：第一部分：已执行的三项性能优化（P1 / P / 第二部分：分析 1 — O1 端口清单与 z / 第三部分：分析 2 — czsc_mi 分离 / 汇总

#### W123 · W123 czsc_mi 前后端分离部署交付说明
- 产物：`W123_czsc_mi前后端分离部署_交付说明.md`
- 核心：│  https://o1.zzhappyxiaowu.dpdns.org:18601
- 结构：一、最终架构 / 二、改了什么 / 三、验证结果（全部通过） / 四、资源效果（切流前 → 后） / 五、对外访问与回滚 / 六、注意事项 / 遗留

#### W124 · W124 SQL 端点加固与 O1 swap 交付说明
- 产物：`W124_SQL端点IP白名单与O1_swap加固_交付说明.md`
- 核心：### 1. O2：/sql 端点加来源 IP 白名单nginx 层
- 结构：一、改了什么 / 二、验证结果（全部通过） / 三、回滚（如需） / 四、注意事项

#### W130 · W130 zz:18443 HTTPS 反代 20860 订阅失败 分析与修复
- 产物：`W130_zz_18443反代20860订阅失败_修复交付说明.md`
- 核心：proxy_temp_path       /home/ai/ai_runner/quartz/web/run/nginx_proxy; client_body_temp_path /home/ai/ai_runner/quartz/web/run/nginx_client_body;
- 结构：一、配置结构（`quartz/web/ngi / 二、真正的根因 / 三、修复内容 / 四、验证结果 / 五、正确的订阅地址 / 六、回滚

#### W131 · W131 zz 20860 关闭公网直连（仅允许 nginx 本机反代）
- 产物：`W131_zz_20860关闭公网直连_仅本地反代_交付说明.md`
- 核心：改 serve.py备份 serve.py.bak.w131： - address_family = socket.AF_INET6 → socket.AF_INET
- 结构：一、根因 / 二、修复内容 / 三、验证结果 / 四、正确对外入口（唯一） / 五、回滚

#### W134 · W134 交付说明：新增 alt 服务器 + 四机网络拓扑
- 产物：`W134_新增alt服务器_网络拓扑_交付说明.md`
- 核心：┌─────────────────────┼─────────────────────┐
- 结构：一、alt 服务器画像（实测） / 二、四机网络拓扑 / 三、与其他机的关系定位

#### W135 · W135 交付说明：alt 部署 233boy 节点 + czsc_mi 全栈（独立库）
- 产物：`W135_alt部署233boy与czsc_mi全栈_交付说明.md`
- 核心：- proot 沙箱容器：PID 1 = tini，无 systemd装了也用不了；无 docker.sock、无 iptables、无原生 crontab。
- 结构：一、三项任务结论 / 二、alt 环境关键约束（决定了部署方式） / 三、任务 2：233boy + Realit / 四、任务 3：czsc_mi 全栈（独立库） / 五、已知限制 / 待办 / 六、运维速查（alt）

#### W138 · W138 alt 端口开放：Web HTTPS + VLESS 25745 入订阅（2026-11-23）
- 产物：`W138_alt端口开放_Web_HTTPS与VLESS_25745入订阅_交付说明.md`
- 核心：altare 控制台新开放两个端口，用户明确的域名绑定规则：
- 结构：一、用户需求与域名规则（关键） / 二、VLESS 节点：17220 → 257 / 三、czsc_mi Web：25825 HT / 四、过程中的坑与纠正（重要） / 五、最终状态 / 六、待用户确认

#### W139b · W139b FIClash 兼容：为 alt VLESS Reality 新增无 flow 节点（2026-11-23）
- 产物：`W139b_FIClash兼容_新增无flow_VLESS节点_交付说明.md`
- 核心：用户反馈：alt 的 VLESS 节点在 v2rayng 能连、FIClashMihomo 内核完全连不上。
- 结构：一、问题定位 / 二、改动内容 / 三、用户操作指引 / 四、验证状态 / 五、遗留 / 注意

#### W139c · W139c alt Web(25825) 无法访问诊断与替代地址（2026-11-23）
- 产物：`W139c_altWeb25825访问失败_诊断与替代地址_交付说明.md`
- 核心：https://alt.zzhappyxiaowu.dpdns.org:25825 无法访问，不是服务端故障，而是 DNS 入口问题。
- 结构：一、结论 / 二、诊断过程与证据 / 三、用户采用方案 / 四、未采用方案（备查） / 五、最终状态

#### W139 · W139d alt 节点改 VMess+TLS 兼容 FIClash（2026-11-23）
- 产物：`W139d_alt节点改VMess+TLS兼容FIClash_交付说明.md`
- 核心：用户反馈：alt 节点在 v2rayng 能连、FIClashMihomo 内核完全连不上。
- 结构：一、背景与决策 / 二、O1 参考配置（实测读取） / 三、alt 改动 / 四、验证 / 五、用户操作 / 六、遗留 / 注意

#### W139 · W139e — alt Web（25825）白屏修复：nginx 缓冲 + gzip
- 产物：`W139e_altWeb白屏修复_nginx缓冲与gzip_交付说明.md`
- 核心：https://se-sto04.tryaltare.ai:25825/ 页面加载后显示空白页。
- 结构：一、问题现象 / 二、诊断结论 / 三、修复措施 / 四、验证结果 / 五、待办 / 提醒

#### W139 · W139f — alt 证书自动续签（续签后自动同步 nginx + xray）
- 产物：`W139f_证书自动续_sign hook同步nginx与xray_交付说明.md`
- 核心：alt 上 alt.zzhappyxiaowu.dpdns.org 的证书由 acme.shCloudflare DNS-01 + ZeroSSL签发并已 --install-cert 到 /etc/nginx/ssl/alt/，crontab 里也有每天 4 次的续签检查。但存在两个缺口：
- 结构：一、背景 / 要解决的问题 / 二、实现方案 / 三、验证结果 / 四、下次续签预期行为 / 五、相关文件 / 六、提醒

#### W139 · W139g — alt Web 能进等待界面但一直转圈：Streamlit WebSocket Origin/Host 
- 产物：`W139g_altWeb一直转圈修复_Streamlit_WebSocket白名单_交付说明.md`
- 核心：https://se-sto04.tryaltare.ai:25825/ 已能加载前端白屏问题 W139e 已解决，进入"等待界面"，但内容一直刷不出来、持续转圈。
- 结构：一、问题现象 / 二、根因 / 三、修复措施（双保险） / 四、验证结果 / 五、备注 / 六、相关文件

#### W144 · W144 gcloud VLESS 节点超时 —— 诊断与 GCP 放行 8443 指引
- 产物：`W144_gcloud节点超时诊断与GCP放行8443指引_交付说明.md`
- 核心：节点超时的唯一原因是 GCP 云平台防火墙未放行 8443 入站端口。gcloud 上的 xray 服务端、证书、UUID、订阅配置全部正常，无需改动。放行 8443 后节点立即恢复。
- 结构：一、结论（一句话） / 二、诊断证据（实测 2026-11-23） / 三、你需要做的一步：在 GCP 放行 TCP / 四、放行后如何验证 / 五、补充说明

#### W144 · W144 最新交易数据停在 11-20 修复 + alt 依赖在线安装
- 产物：`W144_最新交易数据停更与alt依赖在线安装_交付说明.md`
- 核心：## 二、问题2：alt 缺 stock-web 的根因与在线安装
- 结构：一、用户反馈的两个问题 / 二、问题2：alt 缺 stock-web  / 三、问题1：数据停在 11-20 的完整因果 / 四、注意 / 遗留

#### W147 · W147：后台任务台账改为「真正的表格」+ 内嵌报告详情/Excel 下载链接
- 产物：`W147_后台任务台账改为真正表格含详情与Excel链接_交付说明.md`
- 核心：- 报告详情↗ → ?scan_job=<ID>&at=<TOKEN>，target="_blank" 新标签页直达扫描结果详情页； - Excel下载 → 由 excel_resolver 决定：
- 结构：一、你反馈的问题 / 二、根本原因（不是部署遗漏，是实现不符） / 三、本次改动 / 四、验证结果 / 五、部署与重启方式 / 六、用户侧效果

#### W151 · W151 — Nodaroo Python.generic 容器集成 czsc_mi 可行性评估
- 产物：`W151_Nodaroo_Python.generic集成czsc_mi可行性评估.md`
- 核心：Nodaroo 是 2026 年 11 月才上线的游戏/应用面板托管Discord 登录，控制台基于开源 Heliactyl，即 Pterodactyl 系面板。它的 Python.generic 就是 Pterodactyl 的标准 generic-python egg，本质是一个受面板管控的容器：
- 结构：一、Nodaroo 是什么（必须先厘清的定位 / 二、czsc_mi 的部署硬约束（对照表） / 三、三种集成方案与推荐度 / 四、落地前必须验证的 5 个问题（最小 Po / 五、最终建议

#### W151 · W151 交付：一键启停脚本 + ALT 日报修复 + Nodaroo 评估
- 产物：`W151_一键启停_日报修复_Nodaroo评估_交付说明.md`
- 核心：## 需求 1：一键启停脚本O1/O2 继续运行，未停用
- 结构：需求 1：一键启停脚本（O1/O2 继续运行 / 需求 2：ALT 18:00 日报失败（`/ / 需求 3：Nodaroo Python.ge / 变更清单

#### W152 · W152 — 在 Nodaroo 上部署"Bless TLS 节点"可行性评估
- 产物：`W152_Nodaroo部署Bless节点可行性评估.md`
- 核心：docker run -d --name blessnetwork-node -p 9527:9527 \ --env-file .env -v $PWD/node-data:/app/keys \
- 结构：〇、先澄清"Bless TLS 节点"指什么 / 一、Bless b7s 节点的部署要求（官方 / 二、Nodaroo Python.gener / 三、逐项对照：为什么不可行 / 四、唯一的"绕路"设想及其代价（不推荐） / 五、最终结论

#### W153 · W153 Nodaroo 部署 Bless "成功案例"真相与评估修正
- 产物：`W153_Nodaroo部署Bless成功案例真相与评估修正.md`
- 核心：关键点：用户看到的"成功案例"和我上一版评估的，根本不是同一个东西。上一版的硬约束无 Docker、无 root、无 9527 入站、无 volume对官方节点依然完全成立；但它挡不住一个只需要 node main.js 发心跳的脚本。
- 结构：一、先纠正我上一版评估的边界 / 二、网上"成功案例"到底是什么 / 三、脚本实际在做什么（源码级剖析） / 四、为什么恰恰能在 Nodaroo 上"成功 / 五、但这是作弊，不是节点——必须知道的风险 / 六、两条路径总对照 / 七、给你的建议 / 附：本次核查的证据来源

#### W154 · W154 Nodaroo 部署 czsc_mi 教程勘误与修正方案
- 产物：`W154_Nodaroo部署czsc_mi教程勘误与修正方案.md`
- 核心：### ❌ 致命错误 1：Streamlit 入口文件路径写错
- 结构：一、逐条勘误（对照用户提供的教程） / 二、修正后的可落地方案（目标：Web 看板能 / 三、对教程"两个待确认问题"的回答 / 四、结论

#### W155 · W155 Nodaroo 部署 v2ray 方案勘误与修正
- 产物：`W155_Nodaroo部署v2ray可行性勘误与修正.md`
- 核心：补充事实：v2fly/v2ray-core 仍在维护，最新 v5.53.02026-08，有 QUIC 安全更新。下载格式：
- 结构：一、你方案里写对的部分（确认） / 二、4 个致命盲点 / 三、修正后的可落地步骤（若仍要试） / 四、一个更省事的替代：单端口代理面板 / 五、结论

#### W157 · W157 O1/O2 同时跑 OCI 抢机 · 错开可用性域 交付说明
- 产物：`W157_O1O2同时跑OCI抢机_错开可用性域_交付说明.md`
- 核心：- 建立 /home/zengjuly/oci-grab/，从 O2 复制完整工具链：oci_grab.py、start.sh、config.env、oci_api_key.pem、instance_key.pub、probe_oci.py、config.env.example。 - 私钥 MD5 校验一致d97856d0...，确认凭证无损复制；权限 config.env/pem 为 600。
- 结构：1. 结论 / 2. 做了什么 / 3. 验证结果 / 4. 需注意的两点 / 5. 运维速查

#### W157 · W157 W156 分发 O2/ALT + pipeline 集成 watch check 交付说明
- 产物：`W157_W156分发O2ALT与pipeline集成watch_check_交付说明.md`
- 核心：- W156 全部分发到 O2/ALT：14 个文件12 个功能文件 + 新版 pipeline + 测试，md5 与 zz 源完全一致，缓存已清。
- 结构：1. 结论 / 2. 需求①：W156 分发 O2/ALT / 3. 需求②：pipeline 集成 wat / 4. 验证结果 / 5. 使用与运维

#### W165 · W165 · zz submerge 改为「5 次领取 + 测延迟选优 10 + 合并固定 4」
- 产物：`W165_zz_submerge改为5次领取测延迟选优10合并固定4_交付说明.md`
- 核心：固定 4 节点、serve_token、输出路径等其余配置未改动。serve.py 与 cron 均无需改动脚本路径不变。
- 结构：需求 / 背景（改造前状态） / 关键发现 / 改造内容 / 部署与验证（zz） / 生效方式 / 回滚

#### W166 · W166 · 新增服务器 O3 全栈部署交付说明
- 产物：`W166_新增O3服务器_全栈部署_交付说明.md`
- 核心：- 二进制：xray v26.11.9Xray-linux-arm64-v8a.zip、anytls v0.0.13anytls_0.0.13_linux_arm64.zip，均下载自 GitHub release。
- 结构：一、O3 机器画像（实测） / 二、六项任务完成情况 / 三、节点（任务 1） / 四、czsc_mi 全栈（任务 2） / 五、个人配置与 mi_fav `o3/` 同 / 六、HTTPS 与证书自动续签（任务 4） / 七、拓扑更新（任务 5） / 八、功能验证（任务 6） / 九、运维速查（O3）

#### W167 · W167 全服务器时区统一为东八区（Asia/Shanghai UTC+8）
- 产物：`W167_全服务器时区统一东八区_交付说明.md`
- 核心：将全部服务器时区统一为东八区Asia/Shanghai，CST，UTC+8，保证 MACD 11:31/14:45、观测条件周期心跳、每日 18:00 日报等定时任务的时点口径一致。
- 结构：一、需求 / 二、涉及服务器与连接方式 / 三、检查结论（关键） / 四、执行动作（幂等固化） / 五、最终验证（2026-11-26 07:4 / 六、备注

#### W180 · W180 · 全服务器启用 BBR 网络优化（2026-11-26 23:xx）
- 产物：`W180_全服务器启用BBR网络优化_交付说明.md`
- 核心：sysctl -w net.core.default_qdisc=fq
- 结构：一、结果总览 / 二、启用方式 / 三、验证 / 四、ALT 无法开启的原因（需宿主侧操作） / 五、影响面

#### W181 · W181 · O2 证书告警误报屏蔽（2026-11-27）
- 产物：`W181_O2证书告警误报屏蔽_交付说明.md`
- 核心：告警：【证书告警 · O2】certctl verify 检测到异常，时间 2026-11-27 04:28，退出码 1。
- 结构：一、告警与结论 / 二、根因 / 三、处理 / 四、验证 / 五、恢复原配置（如需）

#### W187 · W187 批量估值同步 + 股息率独立列 — 交付说明
- 产物：`W187_批量估值同步与股息率_交付说明.md`
- 核心：valuations-snapshot --thscodes 单批上限 100 只，250 只自选股分 3 批：
- 结构：一、实测数据（O3，2026-11-28） / 二、改动（提交 `01c7eb9..8dfc / 三、验证 / 四、部署状态 / 五、性能与口径小结

#### W194 · W194 交付说明：Ubuntu/Debian 启用 zram（O2 / O3 完成）
- 产物：`W194_zram启用_O2O3_交付说明.md`
- 核心：- 三台目标机是 Ubuntu 26.04，zram-config 0.8build1 在仓库中可用apt-cache policy zram-config 有候选，用户给的 sudo apt install -y zram-config 直接可用。
- 结构：一、结果总览 / 二、为什么这条命令够用 / 三、执行步骤（两台成功机） / 四、验证结果 / 五、O1 / ZZ 受阻说明（重要） / 六、SSH 恢复后的补部署命令 / 七、回滚

#### — · 诊断报告：watermelonstudy 11000 端口公网不可达
- 产物：`watermelonstudy_11000不可达_诊断报告.md`
- 核心：服务本身完全健康，故障在公网入口层，不在 watermelonstudy。
- 结构：一、结论摘要 / 二、网络拓扑（实测） / 三、根因 1：frpc.toml 中 pro / 四、根因 2：外部 IPv6 入站疑似被拦（ / 五、修复方案 / 六、权限与未验证项

#### — · 服务器配置分析与优化建议
- 产物：`服务器配置分析与优化建议.md`
- 核心：/ 仅剩 3.7G，fstab 写的是 errors=remount-ro。一旦写满，根文件系统会被强制以只读挂载，届时所有写入数据库、日志、缓存、cron 落盘会集体失败，服务表现诡异且难以恢复。
- 结构：一、配置快照 / 二、关键风险（P0，建议优先处理） / 三、重要问题（P1） / 四、优化建议清单（按优先级） / 五、明确不建议盲目做的事 / 六、落地前需你确认的事项

## 十七、故障诊断 / 根因复盘（6 份）

#### W94 · W94 技术文档：B 六门闩诊断 / D `--as-of` 历史回放
- 产物：`W94_技术文档_六门闩诊断与asof回放实现.md`
- 核心：上一轮11-14 00:03断言「系统判 0 是对的、10-23 只是编辑时间、没有行情」。用户补充发帖时间线后，用 stock_kline_data 真实历史 K 线 + core 权威函数对拍，结论更正为：
- 结构：1. 背景：本轮诊断对上一轮结论的修正 / 2. 六门闩的权威定义（来源） / 3. B：`resonance_diag.p / 4. D：`--as-of` 回放的零侵入实 / 5. 验证矩阵 / 6. 待你拍板的口径事项（本次未动，避免擅自

#### W96 · W96 交付说明：Streamlit 瘦身 + 下线 Hermes
- 产物：`W96_Streamlit瘦身与Hermes下线_交付说明.md`
- 核心：机器：4 vCPU / 3.7 GiB 内存 / 3.9 GiB swapswappiness=60，回放峰值时可用内存只剩 122 MiB、swap 用掉 2.8/3.9 GiB、load 4.99。
- 结构：一、问题定位（实测） / 二、Hermes 下线 / 三、Streamlit 瘦身（四层） / 四、效果（同一进程实测，AppTest 无头 / 五、验证 / 六、边界与后续建议 / 七、提交

#### W106 · W106：全仓清除硬编码绝对路径（可移植性修复）
- 产物：`W106_全仓去硬编码绝对路径_交付说明.md`
- 核心：用户反馈：O2 上的历史测试 test_w86_accumulation.py 硬编码了 O1 的绝对路径
- 结构：一、背景与问题定位 / 二、修复方案 / 三、改动清单（22 个文件） / 四、验证结果 / 五、提交与推送 / 六、备注

#### W126 · W126 zz:18000 语义搜索 502 修复交付说明
- 产物：`W126_zz语义搜索502_修复交付说明.md`
- 核心：浏览器IPv6 → zz 域名:18000 → zz 用户态 nginxQuartz, TLS+BasicAuth
- 结构：一、链路与根因 / 二、修复内容 / 三、验证结果 / 四、运维速查 / 五、遗留说明

#### W127 · W127 语义搜索服务从 czsc_mi 解耦为 quartz 专属服务
- 产物：`W127_搜索服务从czsc_mi解耦为quartz-search_交付说明.md`
- 核心：结论：不存在"两家共用"。这是历史遗留的命名错误——一个纯 quartz 的服务被起名成 czsc-mi-search。解耦 = 改名归位，无需拆进程、无需新端口。
- 结构：一、诊断：所谓"共用"其实是命名误导 / 二、解耦操作 / 三、验证结果 / 四、最终服务归属 / 五、运维速查

#### W162 · W162 交付说明：台账 Excel 下载链接修复 + 后台记录清空/限 10
- 产物：`W162_台账Excel下载链接与记录上限_修复交付说明.md`
- 核心：- 备份：mystery_cache.db.bak.w162zz 2.58GB / O2 2.86GB / ALT 2.87GB。 - 清空 bg_task_log：zz 16→0、O2 21→0、ALT 28→0。
- 结构：一、用户反馈 / 二、根因 / 三、修复内容 / 四、验证 / 五、用户侧确认 / 六、备注

## 十八、评估 / 调研 / 附件 / 其他（12 份）

#### W95 · W95 技术文档：①高位风控三态 / ②两口径对拍 / ③回放展示层历史化 / ④全市场回放
- 产物：`W95_技术文档_高位风控三态与回放展示层历史化.md`
- 核心：W94 交付后列出的 4 个待拍板事项，本轮按用户「执行 1 2 3 4」全部落地：
- 结构：1. 范围 / 2. ①「大盘非高位」门闩三态 / 3. ② `yearline` / `ma` / 4. ③ as-of 回放展示层历史化 / 5. ④ 全市场 `2026-01-14`  / 6. 运维速查 / 7. 改动文件

#### W96 · 瘦身结果复查报告（W96 上线近 2 天后）
- 产物：`W96_瘦身结果复查报告.md`
- 核心：结论：瘦身结果稳定有效，生产无需再改。线上代码齐全、空载内存低、系统无 thrash、Web 零重启；一次多轮压测报出的「增长」经源码核实为 AppTest 测试框架的假象，不是生产行为。
- 结构：一、线上代码核对：W96 改动全部在位 / 二、生产实测：稳定，且内存可回收 / 三、多轮压测报「增长」的定性：AppTest / 四、结论与遗留建议

#### W100 · W100 交付说明 — 大盘腿新增「放量突破」口径（涨 + 量倍增 + 破量5日均线）
- 产物：`W100_大盘腿放量突破口径_交付说明.md`
- 核心：- 用户拍板：①新增并设为生产默认；②成交量倍增倍数默认 1.5×、可配置；③三条件组合采用推荐的「三条件同时满足」
- 结构：1. 需求与判定口径 / 2. 代码改动清单 / 3. 可配置方式（三处，优先级递增） / 4. 生产覆盖层处理（重要） / 5. 验证结果 / 6. 影响面提示

#### W104 · W104 · 拼音首字母搜索 + 外部依赖升级/安装脚本
- 产物：`W104_拼音首字母搜索与依赖运维脚本_交付说明.md`
- 核心：- 个股页「选股票」「添加自选」、板块页「选择板块/钻取成分股」的搜索框，输入拼音首字母即可命中：
- 结构：一、拼音首字母匹配（需求1） / 二、外部依赖一键升级脚本（需求2） / 三、新系统一键安装脚本（需求3） / 四、验证与提交

#### W142 · W142 交付说明：mi_fav 配置迁入（权限阻塞，待授权后推送）
- 产物：`W142_mi_fav配置迁入_权限阻塞待处理_交付说明.md`
- 核心：任务：用提供的 token 访问 czsc_mi / mi_fav，并把现有配置迁入 mi_favPrivate
- 结构：一、Token 与仓库核验结果 / 二、已完成的配置整理（15 个文件，全部就绪 / 三、待你操作（二选一） / 四、授权生效后我将执行 / 五、安全提醒

#### W142b · W142b mi_fav 配置迁入完成 —— 推送成功
- 产物：`W142b_mi_fav配置迁入完成_推送成功_交付说明.md`
- 核心：README.md                        # 仓库说明 + 安全须知 + 目录结构
- 结构：一、结果 / 二、入库文件清单（15 个） / 三、过程要点 / 四、后续建议（可选，未执行）

#### W147 · W147_台账表格效果预览.html
- 产物：`W147_台账表格效果预览.html`
- 核心：附件产物：W147_台账表格效果预览.html（二进制/预览/数据文件，作为规格基准或视觉参照保留）
- 结构：（HTML 附件产物，内容详见文件）

#### W164b · W164b 交付说明：已申请 PAYG，停止所有 OCI grab
- 产物：`W164b_停止所有OCI抢机_交付说明.md`
- 核心：全部 OCI grab 已停止，且已移除自启，重启后不会复活。
- 结构：一、结论 / 二、执行动作 / 三、验证结果（两机均通过） / 四、如需恢复（备用）

#### — · czsc_mi 优化前沿核查（P2-5，2026-11-04）
- 产物：`czsc_mi_优化前沿核查.md`
- 核心：当前代码库在安全、索引、向量化写入、DB 级指纹缓存、Web 缓存、测试覆盖上均已到位。继续"优化"的明确高收益安全点已经很少；后续若要推进，建议方向是：① 专项审计死代码并清理；② 补更多行为回归测试；③ 或转向功能/数据质量层面的改进，而非性能微观优化。
- 结构：本轮微优化：缓存失效路径去重归一 / 全层优化核查结论：数据层已成熟，安全高收益点 / 剩余可选项（均为边际 / 需谨慎，未自动应用 / 结论

#### — · czsc_mi 大模块拆分评估（P2-3）
- 产物：`czsc_mi_大模块拆分评估.md`
- 核心：- db.py 是无状态纯数据访问层，是最适合做非破坏性 Mixin 提取的地方；但 20 处依赖意味着
- 结构：1. 现状与依赖面 / 2. 最小安全拆分方案（公开 API 零变化 / 3. 保障与验证 / 4. 建议执行顺序 / 5. 决策点

#### — · 每日股票分析报告_回放_20260114.xlsx
- 产物：`每日股票分析报告_回放_20260114.xlsx`
- 核心：附件产物：每日股票分析报告_回放_20260114.xlsx（二进制/预览/数据文件，作为规格基准或视觉参照保留）
- 结构：（XLSX 附件产物，内容详见文件）

#### — · 道德经（五千言）· 第72章起两两合并
- 产物：`道德经_第72章起两两合并_字数不变.md`
- 核心：民不畏威，则大威至。无狎其所居，无厌其所生。夫唯不厌，是以不厌。是以圣人自知，不自见；自爱，不自贵。故去彼取此。
- 结构：合第72章（原第七十二章 + 第七十三章） / 合第73章（原第七十四章 + 第七十五章） / 合第74章（原第七十六章 + 第七十七章） / 合第75章（原第七十八章 + 第七十九章） / 合第76章（原第八十章 + 第八十一章）

#### W509 · 观测条件动态标的检测修复（O3 生产缺陷）
- 产物：`docs/W509_观测条件动态标的检测修复_自测交付.md`
- 核心：修复检测层误查不存在的 SQL `watchlist` 表导致动态规则零展开；检测层与展示层统一从
  `native_data::watchlist_items` / `board_symbols_map` 取数，逐字对齐 Python `_target_records`。
- 结构：一、现象（n_rules=507，动态规则 0 行） / 二、根因（SQL 幽灵表 vs watchlist.json） /
  三、修复（native_data 公共入口 + native_watch_check::expand_target_records） /
  四、自测（server 58 / core 35） / 五、O3 验证（507→784，动态命中 125/6/6） /
  六、CI/提交/文档（CI run `47270047099` success，sha `00c385b`）

#### W510 · 观测条件通知开关类型修复（W509 后续）
- 产物：`docs/W510_观测条件通知开关类型修复_自测交付.md`
- 核心：规则级 `notify` 在 SQL 中是整数 `1/0`，原 `as_bool()` 判断恒 false 导致飞书永不发送；
  新增 `rule_notify_enabled()` 兼容 int/bool。
- 结构：一、两层问题（验证副作用 + 真实类型缺陷） / 二、修复 / 三、自测（server 59） /
  四、O3 验证（PID 591090，`notified=3`） / 五、周期心跳口径 /
  六、提交/CI/文档（CI run `47277054845` success，sha `b219093`）

#### W511 · 观测通知命中标的显示股票名称（W510 后续）
- 产物：`docs/W511_观测通知标的名称修复_自测交付.md`
- 核心：`expand_target_records` 的 board 分支 `name` 写死空串、静态标的空名未兜底，
  导致飞书/Web 列表 fallback 到规则名；新增 `name_by_symbol` 从 watchlist 回填真实名称。
- 结构：一、现象（代码后跟规则名） / 二、根因（board name 空串） / 三、修复（按 symbol 回填） /
  四、自测（server 62 / core 35） / 五、O3 验证（PID 594788，本地捕获 3 条正文） /
  六、提交/CI/文档（CI run `47287128071` success，sha `5f3e8d1`）

#### W512 · 观测提醒条件图标 + 逐标的表格
- 产物：`docs/W512_观测提醒条件图标与逐标的表格_自测交付.md`
- 核心：条件结果按方向着色（✅站上金叉/❌跌破死叉/⚪不成立），通知改为飞书 post 表格，
  每个命中标的一行且条件取自身求值（修复 `last_summary` 错位）。
- 结构：一、需求 / 二、实现（watch_eval + native_watch_check） / 三、自测（server 64 / core 37） /
  四、O3 验证（PID 601084，本地捕获 3 条 post 消息） /
  五、提交/CI/文档（CI run `47306215566` success，sha `aa32b91`）

#### W514/W516 · 所有功能入口切换 Rust 原生（全链路去 Python CLI）
- 产物：`docs/W516_所有入口切换Rust_自测交付.md`
- 核心：W514 新增 `native_scan_report`（4 sheet Excel + HTML + 换手QA + scan 飞书通知，复用 scan_table 66 列 / native_market_detail / resonance）；W516 把 `launch_scan` 从 `czsc-mi scan --report` 切到 `mystery-server --bg-scan`，`watchlist priority` 切到 `native_watchlist::set_priority_rust`。
- 结构：一、切换前后对比 / 二、实现要点 / 三、自测（69 passed，release success） / 四、O3 实测（隔离 + 生产 Web API，engine=native-rust，进程实测非 Python） / 五、数据铁律 / 六、结论。
- 边界：rebuild（数据维护）+ crontab 数据同步 + mifav-sync 按"不动数据"原则保留 Python（数据层非业务流程）。
- 提交：sha `dd230b4`，CI run `47337798987` success；设计文档 `66d4d01`（[skip ci]）

#### W517-520 · 扫描报告四区块空值修复（三浪/250/指数研判/行业板块）
- 产物：`docs/W517_扫描报告空字段修复_自测交付.md`
- 根因：W516 切 Rust 后扫描未调 `wave3`/`yearline_wave` 策略模块，payload 无对应字段；sector 只有名称无代码；缺强相关个股明细区。
- 核心：W517 `native_bg_scan::attach_strategies` 读日K调 `wave3::evaluate_portfolio_from_rows` + `yearline_wave::evaluate` 写 payload（逐字段对拍 Python 零差异）；W518 行业名称反查 `ths_` 代码；W519 吸筹结论用完整 conclusion；W520 行业板块 sheet 对齐 Python 14 列 + 240 强相关个股明细行。
- 验证：job38 全量扫描（255只）三浪/250 空0/255、行业板块273行、Web report-context related 240行；cargo test 69 passed；engine=native-rust。
- 提交：sha `8786af4`，CI run `47350270708` success；设计文档回填（[skip ci]）

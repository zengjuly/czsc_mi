# W94 技术文档：B 六门闩诊断 / D `--as-of` 历史回放

> 版本 `v0.10.51` · commit `c1db118`（本地，未 push）
> 设计原则：**纯展示层零改判 / core 零 IO / 回放杜绝未来函数 / 台账隔离 / 全市场仍分批不 OOM**

---

## 1. 背景：本轮诊断对上一轮结论的修正

上一轮（11-14 00:03）断言「系统判 0 是对的、10-23 只是编辑时间、没有行情」。用户补充发帖时间线后，用 `stock_kline_data` 真实历史 K 线 + core 权威函数对拍，结论更正为：

```
                上证收盘   MA腿        年线腿(严格)   站年线/多头排列
2026-01-14      4126.1    向上·高位    向上·高位      True / True
2026-10-23      3690.5    向下·低位    向下·低位      False / False
2026-11-13      3634.3    向下·低位    向下·低位      False / False
```

关键点：
1. 生产库全历史 `true_resonance=0` 只说明「所有 job 都基于最新 K 线跑」，**不能证明历史日期没有三振**。
2. 系统严格腿（`analyze_market_trend_yearline`：需 `close>MA250` 且 `MA5>MA20>MA60>MA250`）测「趋势确认后」；人工三振看「大资金进场那一刻」（底部放量启动首日）。这是**口径阶段差**，不是 bug。
3. 库内历史齐全（1992~2026-11-13，1/14 5468 只 / 10-23 5581 只当日 K 线），回放可行。

---

## 2. 六门闩的权威定义（来源）

`core/resonance.py::calculate_resonance_score` 的 `gates`：

```python
gates = {
    f'共振评分≥{thr}': score >= thr,
    '资金活跃':        capital_active,
    '大盘向上':        market_trend == '向上',
    '行业向上':        industry_trend == '向上',
    '个股严格腿':      stock_ok,           # 基础过滤 AND 均线多头
    '大盘非高位':      market_position != '高位',
}
is_true = all(gates.values())
```

`core/mystery_rules.py::three_resonance_analysis` 把结果落成中文键 payload（`mystery.resonance`）：
`共振评分 / 共振口径.真三振阈值 / 资金活跃 / 大盘趋势 / 行业趋势 / 个股严格腿 / 大盘位置 / 真三振 / 共振口径 / 指数滞后天数 / 大盘腿降级`。

**决定性发现**：生产 payload 里没有 `gates` / `reject_reasons`（那是 `calculate_resonance_score` 的返回，`three_resonance_analysis` 只挑了部分字段存入）。所以 B 面板必须**从中文键 payload 反推六门闩**，而不是指望现成 gates —— 这也是为什么新增独立模块而不是改 core。

---

## 3. B：`resonance_diag.py` 设计

```
row_gates(d)          单只 payload → 六门闩 {key: True/False/None}
effective_options()   取本次生效口径（阈值/大盘腿 mode 从 payload 自身读）
market_leg_snapshot() 全池共用大盘腿快照（趋势/位置/滞后/降级）
diagnose(rows, indexes, as_of)  全池聚合 → Web/Excel/HTML 唯一数据源
diag_sheet_rows()     → Excel 工作表二维行
```

- **零取数、零重算**：只读 `payload['mystery']['resonance']`，不调 analyze、不碰 DB、不改 `true_resonance`。
- **不伪造 unknown**：无 resonance 字段时门闩返回 `None`，单独计「未知」列，不并入否决数。
- **阈值不硬编码**：`共振口径.真三振阈值` 取当次扫描生效值（生产当前 70，W73 默认 80，用户网页可改）。
- **口径阶段差文案**：`stage_note` 明确写"系统测趋势确认后 / 人工看资金进场那一刻"，并给出 `--as-of` 命令。

三处渲染共用 `diagnose()`，避免口径漂移：
- Web：`_render_resonance_diag()`（`st.expander`，真三振=0 时默认展开）；
- Excel：`_fill_diag_sheet(ws, diag)` — `write_excel` 走 `_append_diag_sheet(path)`（落盘），`excel_bytes` 走内存 `wb.create_sheet`，**同一填充函数**；
- HTML：`_diag_block(diag)`。

`_render_market_overview()` 返回的 ctx 新增 `resonance_diag` 键，`_render_scan_table` → `_render_excel_download` 透传，实现「一次聚合、页面 + 下载两处复用」。

---

## 4. D：`--as-of` 回放的零侵入实现

### 4.1 为什么能零侵入

`adapters/market.py` 的 `fetch_bars` / `fetch_index` **本来就有 `end` 参数**，且：
- `KlineRepoMixin.load_kline(code, period, start_date, end_date)` → SQL `AND date<=?`；
- DuckDB `_fetch_from_duckdb` → `AND date <= ?`；
- `_slice(df, start, end)` 再兜一层；
- 周/月由日 K `resample_bars` 派生（日 K 截断 → 周/月天然截断）。

所以只需在 `MarketDataClient` 注入一个「上界」，无需改任何 core / 评分 / 规则。

### 4.2 具体改动

| 位置 | 改动 |
|---|---|
| `__init__` | `self.as_of = (cfg.get('as_of') or os.environ.get('MYSTERY_AS_OF') or '')[:10]` |
| `_clamp_end(end)` | 回放时 `None → as_of`、未来上界 `→ as_of`、更早切片保留 |
| `fetch_bars` / `fetch_index` | 入口 `end = self._clamp_end(end)`；指数因 end 非 None 自然跳过会话级 `_index_cache` |
| `_fetch_daily` | **as_of 分支**：只读 `db.load_kline` + DuckDB(`cache_to_sqlite=False`)，直接 return，绝不进 ths/tdx 在线降级链 |
| `_fetch_index_uncached` | 同上，指数回放只读本地库 |
| `_cache_online_bars` | 回放直接 return（双保险，绝不回写生产库） |
| `_freshness_ref` | 回放返回 as_of，避免「as_of<今天」被判过期误触在线补数 |
| `analyze.py::analyze_one_stock` | 回放 `use_cache and ... and not as_of_mode` → 不读也不写分析缓存（避免历史 trade_date 缓存行污染） |

**为什么必须短路在线链**：`_fetch_daily` 里 `ref = 今天最新交易日`，而 `load_kline(end=as_of)` 的 `db_last = as_of`，`db_last < ref` 恒真 → 会触发 `ths.get_daily` 拉「到今天」的数据，且 `_cache_online_bars` 会 **upsert 回生产库**。即使 `_slice` 能截掉显示，写库污染与未来数据已经发生。回放分支直接只读本地历史库，从根上杜绝。

### 4.3 台账 / OOM / 隔离

- `scan_type='replay'`：独立类型，`_write_scan_batch` / `_prune_old_jobs` 按类型清理，**不挤掉正式 `market`/`watchlist` 台账**。
- `streaming_enabled` 白名单加 `replay` → 全市场 5579 只回放仍走 W89「大盘→板块→个股→组合」每 10 只分批落盘，**不 OOM**。
- `StreamingScan.run()` 与 `_scan_market_impl` 的 resume `trade_date` 用 `svc.market.as_of`（历史截面），不挂到当日正式 job。
- `auto_sync=False` 强制（回放绝不联网同步行情到最新）；`_persist_or_return` 对 `replay` 也并入各大指数（同一 as_of 截断的 client 读取）。
- 报告名 `每日股票分析报告_回放_YYYYMMDD.xlsx/.html`，不覆盖当日正式日报 / 不干扰飞书 xlsx 链接。
- CLI 注入：`args.cfg = dict(args.cfg); args.cfg['as_of']=as_of` + `os.environ['MYSTERY_AS_OF']=as_of`（双通道，覆盖进程池 worker / 报告新建的 service）。

### 4.4 已知边界（诚实标注，未掩饰）

| 数据 | 是否按 as_of 截断 | 说明 |
|---|---|---|
| 个股日/周/月 K | ✅ | 三振个股腿、资金腿、评分主力 |
| 上证指数 K（大盘腿） | ✅ | `fetch_index` 已钳制，决定性门闩 |
| 行业腿（`ctx.industry_up`） | ❌ 当前快照 | 库内预计算行业强度分，无历史时点版本；且非关键否决门闩 |
| 板块展示（`sector_kline`） | ❌ 当前快照 | W85 展示层，不进三振六门闩 |
| 换手 QA（`kline_max`） | ❌ 当前快照 | 只读观测行，不影响结论 |

要把行业腿/板块也历史化，需要它们的历史时序快照，属独立工程。

---

## 5. 验证矩阵

| 层 | 手段 | 结果 |
|---|---|---|
| 纯函数 | `test_w94_resonance_diag.py`（16 例） | 门闩还原、unknown、阈值、聚合、Excel/HTML 区块、零回归 |
| as_of | `test_w94_asof_replay.py`（14 例） | cfg/env 注入、clamp、在线链短路、不回写、replay 分流、CLI 接线/命名、零回归 |
| 全量 | `pytest -m "not integration"` | exit 0（753 例，W84~W92 全部既有用例） |
| 集成 | `pytest -m integration` | 13 passed / 6 skipped |
| e2e | 两金标日真实回放脚本 | K 线截至 = as_of、大盘腿 1/14 向上 / 10-23 向下、六门闩可聚合 |
| 真实命令 | `scan --as-of 2026-10-23 --limit 5 --no-persist --report` | 报告 4 表、命名带 `_回放_`、大盘滤网 3690（当日值） |
| 生产 | job 111 全池诊断 + Web Excel | 三振诊断表内容完整 |
| Web | restart + AppTest | `healthz=200`、整页 `exception: []` |

---

## 6. 待你拍板的口径事项（本次未动，避免擅自改信号语义）

1. **「大盘非高位」门闩**：1/14 是「高位」，被此风控一票否决。是否把它做成可配置/软条件？按 W70/W72 规矩需先定口径 + 金标对拍。
2. **大盘腿口径**：生产当前 `yearline`（严格年线）；`ma`（MA20/MA60）为 W71 基线。回放时可用 `MYSTERY_RESONANCE_MARKET_MODE=ma` 对比两口径在 1/14 / 10-23 的差异。
3. **行业腿/板块历史化**：需要历史强度分时序快照。
4. **全市场回放**：`czsc-mi scan --as-of 2026-01-14 --market --report` 可跑（走 W89 流式分批），本轮未擅自启动（遵守"不手动触发全量扫描"约束）。

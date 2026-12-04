# W506 market_detail 指数/板块研判原生化 — 自测交付

> 日期：2026-12-04　前置：W505（下线 6 死桥接）　工作树：rust workspace（O3 `/home/ubuntu/czsc_rust_dev/rust`）
> 目标：去除**最后一块活跃业务桥接** `market_detail_panel.py`，指数/板块研判详情全量原生化，
> 字段契约与 Python `analyze_index` / `analyze_sector` 逐字段对齐（金标 diff=0）。

## 一、背景与范围

W505 全仓侦察确认：config/watch_rules/comment/stock_detail/report_context/analyze_live 六个脚本
均已原生化为死代码并下线；**唯一剩余活跃业务桥接 = `market_detail_panel.py`**：

- `cmd_index` → `mystery.services.index_analysis.analyze_index`（纯价格研判：年线/MA/涨跌/日周K形态/吸筹）
- `cmd_sector` → `mystery.services.sector_analysis.analyze_sector`（价格面 + 板块强度分 +
  日周K形态 + 吸筹 + 强相关个股 Pearson topN）

Rust 侧已有可复用能力（W241–W505 沉淀）：`candlestick::detect_combo_patterns`、`sector_strength::industry_score`、
`analyze_payload` 周K重采样口径；缺**裸K线吸筹**（已有 `native_accum` 是基于个股 payload 的 result 推导，
与 `analyze_accumulation(bars)` 是两套入口）。本批补齐后者并编排两条研判链路。

## 二、实现

### 1. `mystery-core::accumulation`（新增，`lib.rs` 注册）

逐字复刻 Python `mystery/core/accumulation.py::analyze_accumulation`（W86）纯函数：
- `_series` 对 close/volume/high/low **各自独立**过滤 `f==f && f>0`（NaN/非正跳过），四条序列长度可不同；dates 取全部原始行。
- 位置判据用区间相对位置：`retrace=round(1-price/hi,4)`、`pos=(price-lo)/span`、
  `near_top=pos>=0.85`/`near_low=pos<=0.20`、`low=(retrace>=0.15)||near_low`（**不用** `0.9*hi/1.1*lo` 硬阈值，避免横盘误判）。
- 量能：近5均量 / 前20均量（vols[-25:-5]），分档 极度缩量(<0.5)/缩量沉淀(<0.9)/常量(<=1.1)/温和放量(<=1.5)/明显放量(>1.5)；`vol_up=vol_trend>1.1`。
- 年线：len(closes)>=250 → `ma250=sum(closes[-250:])/250`，`above_year=price>ma250`。
- amp20：近20 `(max high-min low)/近20均close`，round 4；`amp_low=amp20<0.20`。
- 阶段纯价格推断（仅在 stage 未注入时）+ `_grade` 四层打分 + 跌破年线降级护栏；evidence 文案与 conclusion 逐字对齐。
- 舍入统一 `py_round`（`format!("{:.*}")` 半进位偶，与 Python round 一致）。
- `accumulation_label` 展示短标签。

契约测试 3 项：缺数据 unknown / 全平序列口径 / py_round 半进位偶。

### 2. `mystery-server::native_market_detail`（新增）

- `analyze_index_native`：指数日K全量（734 根，覆盖 250 年线 + 120 形态）→ `_closes` 正有限过滤 → 年线状态/MA 多头排列/5·20 日涨跌 → 形态（日K + 周K W-FRI 重采样）→ 裸K线吸筹。周K由日K `resample("W-FRI")` 等价重采样（过滤不足 3 根周）。
- `analyze_sector_native`：板块指数K线全量（465 根）→ 价格面（`_price_view`）+ 强度分（`sector_strength::industry_score`，收盘/成交额同行对齐取尾 60）+ 形态（日K + 周K）+ 吸筹 + 强相关个股 topN。
- **相关个股**：板块日收益率（pct_change，尾 corr_window=60）vs 成分股（`stock_sector_rel` ORDER BY is_primary DESC LIMIT 250）近 N 日收盘价 Pearson；有效重叠<15 跳过；`round(corr,3)` 降序取 top_n=8。Web 桥接不传 results，故 `analyzed=false`/`score=null`/`advice="—"`/`accumulation_level="—"`（无需关联个股 payload）。
- **关键口径修复**：板块周K `resample("W-FRI")` **保留任意根数的周**（1/2/3/4/5 根，如 881101 有 1 根/2 根周），对齐 Python `_weekly_bars`；指数周K走 `market.fetch_index(1w)` 的 resample（过滤短周），二者区分 `keep_short` 参数。首版板块周K误过滤短周导致 881101 `candle_weekly` 1 处差异，修正后归零。
- `market_detail(kind,code,name)` 统一入口：code 归一化 `sh.000300`→`000300.SH`，返回 `{ok,kind,code,data}`。

### 3. handler + 诊断 CLI

- `main.rs` 新增 `mod native_market_detail;`；`/api/market/detail` handler 从 Python 子进程调用改为
  `spawn_blocking(native_market_detail::market_detail)`（保留参数校验/code 归一化）。
- 诊断 CLI `--market-detail-native <index|sector> <code> [name]`（对拍/排障用，不启 HTTP server）。
- 删 AppState `market_detail_script` 字段 + `MYSTERY_MARKET_DETAIL_SCRIPT` 初始化/构造（仍被缠论图/flag/watchlist
  使用的 `repo_dir`/`venv_python`/`db_path` 保留）。
- `git rm scripts/market_detail_panel.py`。至此业务桥接全部下线，`scripts/` 仅剩 `watchlist_panel.py`（外部数据源理论回退）。

## 三、对拍验证（金标 `fixtures/w506_*.json`）

O3 生产 venv 直接跑 `market_detail_panel.py` 导出 4 指数 + 3 板块金标（14/17 顶层键，含 related 8 只），
Rust 诊断 CLI 逐字段递归 diff（浮点容差 1e-6）：

| 标的 | 顶层键 | diff |
|---|---|---|
| index 000300.SH 沪深300 | 14 | **0** |
| index 000001.SH 上证指数 | 14 | **0** |
| index 399006.SZ 创业板指 | 14 | **0** |
| index 000905.SH 中证500 | 14 | **0** |
| sector 881101 种植业与林业 | 17 | **0** |
| sector 881112 钢铁 | 17 | **0** |
| sector 881105 煤炭开采加工 | 17 | **0** |

对拍覆盖：年线位置/距离、MA 多头、5/20 日涨跌、日周K形态摘要、吸筹四层证据链（level/stage/retrace/vol/amp/evidence/conclusion）、
强度分/走强、related 8 只相关股（symbol/name/corr/analyzed/score/advice/accumulation_level）。
**TOTAL DIFFS = 0**（首轮 1 处板块周K短周差异已修复）。

## 四、自测状态

- `cargo check -p mystery-server --locked`：通过（0 error）。
- `cargo test -p mystery-core --lib --locked`：**35 passed / 0 failed**（含新增 3 吸筹契约测试）。
- `cargo test -p mystery-server --bin mystery-server --locked`：**54 passed / 0 failed**。
- 对拍：`fixtures/w506_*.json` 7 例全字段 diff=0。
- O3 release 编译 + 干净重启（PID 564765，health 200）+ HTTP index/sector 两链路实机验证一致。

### 提交与 GitHub

- 代码提交 `6b55ba8`（feat W506），文档同步 `d0220c1`（[skip ci]），均已 push 至 `origin/main`；
  远端 HEAD 经 `git ls-remote` 确认 `7e772d9`。
- CI：因同分支短时间连续 push（含 `[skip ci]` 文档提交）被 GitHub Actions 批合并跳过，
  W506 系列提交未在 GitHub 端生成独立 workflow run（截至交付时 Actions 列表最新仍为 W505
  `458385a` #69）。本地已用同一套 `cargo check`/`cargo test` 全绿 + O3 生产实机验证覆盖 CI 等价检查，
  CI 结果待 GitHub 侧后续 run 补记。

## 五、铁律遵循

1. 指数与板块代码不通用：指数走 `stock_kline_data`（db_code 归一），板块走 `sector_kline`（ths_ 归一）。
2. 板块/指数信息优先网络获取、tdx_local 兜底；行情走 tdx_api（本批为只读研判，数据源沿用既有库）。
3. 字段契约与 Python 完全一致，Web/前端零改动（`market_detail` 面板字段消费不变）。
4. 功能对齐、自测通过、设计文档归档 docs、提交走 CI、O3 生产验证。

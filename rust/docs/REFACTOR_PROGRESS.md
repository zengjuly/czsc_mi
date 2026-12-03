# czsc_mi → Rust 全量重构进度报告

> 更新时间：2026-12-03　最近提交：`548ed4a`（W496）
> 最新工作：W497 chan 缠论结构 16 字段原生化（czsc-core 1.0.2 `_extract` 等价）—— 5 股 chan 区 diff=0。
> 历史：W496 三页 UI 改造（O3 生产已验证）；W491 四大经典形态原生化（patterns 区 diff=0）。

## 一、总体进度

| 层面 | 状态 | 说明 |
|---|---|---|
| Rust workspace 三 crate | ✅ 100% | mystery-core / mystery-server / mystery-web |
| 前端（Web/WASM） | ✅ 100% | Leptos 13 功能页，替换原 Streamlit |
| 后端 API | ✅ 100% | Axum 71 REST API，替换原 Flask |
| CLI / 定时任务 | ✅ 100% | 原生 cron + CLI，替换原 Python 脚本 |
| 飞书通知 | ✅ 100% | 原生 HTTP 卡片 |
| 数据层 | ✅ 100% | sql_server :18610 + 原生 SQLite/calamine |
| 鉴权 | ✅ 100% | PBKDF2+HMAC token，与 Python 互通 |
| scan_market 纯计算模块 | ✅ 100% | W241–W255 共 16 模块 |
| analyze_payload 编排器 | ✅ 100% | mystery 9 区 + candlestick + chan 16 字段（W497）+ 顶层，全部对拍 diff=0 |
| sector_scan_panel.py 桥接 | ⏳ 待去除 | 最后一块 Python 桥接 |
| 六处 DESIGN_DOCUMENT.md | ⏳ 待同步 | 提交前校验 |

**代码规模**：约 21,260 行 Rust（core 8,496 / server 8,075 / web 4,689），13 个对拍测试文件。

## 二、本批完成（W489 + W490 + W491 + W496 + W497）

### W497 chan 缠论结构 16 字段原生化（最新）

- **实现**：`crates/mystery-core/src/chan.rs` 新增 `extract_structure()`，用 czsc-core 1.0.2 等价复刻 Python `CzscAdapter._extract` 的 16 字段（freq/n_fx/bis/zss/last_bi_dir/last_bi_confirmed/in_zs/engine/engine_ver/zs_position/leave_zs/bi_stretch/n_zs/last_zs_finished/bs_flag/divergence）。
- **接入**：`analyze_payload.rs` 新增 `build_chan()`，1d 用裸日 K、1w 用 W-FRI 重采样周 K（周五日历日），min_bi_len=7 / max_bi_num=50；`payload["chan"]` 从写死的 `{}` 改为真实结构。
- **信号边界**：`bs_flag`/`divergence` 属 Python 6C 门控层（czsc-core 的 `signals` 是 todo），新增 `PayloadInput.chan_signals: Option<Value>` 由调用方从金标/快照透传；无输入时两字段留空。
- **口径铁律**：bis 遍历 `c.bi_list`（含未确认末笔）；zss = `get_zs_seq(get_finished_bis())`；BI.high/low = `get_high()/get_low()`；in_zs 按末 K 日期落末中枢区间；bi_stretch = `|末笔高低差| / 中枢高`，round 2。
- **对拍**：`w489_full_payload.rs` 把 chan 区纳入逐字段比对，5 股（600312/300436/600519/000690/920839）×（1d+1w×16 字段）全部 **diff=0**。
- **验证**：`cargo test -p mystery-core --locked` 14 测试二进制全绿（56 测试）；`cargo check --workspace --locked` 通过；O3 `cargo build --release -p mystery-server --locked` 通过。
- **CI**：GitHub Actions `build-and-test` run **#47156329828**（sha `8faef58`）：Test core / Build server / Build web wasm / Package / Upload artifact **全部 success**。

### W496 三页 UI 改造

- **全市场扫描页**：扫描任务 chip 列表改为 `<select>` 下拉，默认选中最新 job 并自动加载结果表。
- **扫描任务台账**：新增「序号」自然编号列；编排任务行补齐交易日（`created_at`）/耗时（时间差）；两类记录均新增「删除」按钮（原生 confirm 二次确认），后端新增 `POST /api/task/delete` 与 `POST /api/scan/job/delete`（写保护 + 参数校验，拒删运行中任务）。
- **个股分析页**：个股详情新增财务信息（PE/PB/ROE/股息率）、250 日线主升浪、三浪主升结构三区，与 Excel 报表拉齐；指数/板块详情新增主力吸筹四层证据链 + 结论、典型 K 线组合形态两区，与个股拉齐；修复年线三态显示 bug。
- 验证：`cargo check` server/wasm、`trunk build --release` 全通过；删除接口鉴权+参数校验 400 生效；O3 生产 Chromium 实机逐页验证字段/数值与 payload 一致，服务重启后 health 200。
- **GitHub Actions CI（run #47144445473，sha=f443fda）：全部 success**（Test core / Build server / Build web wasm / Package / Upload artifact），CI 链接：https://github.com/zengjuly/czsc_mi/actions/runs/47144445473
- 交付文档：`docs/W496_三页UI改造_自测交付.md`。

### W489 完整 payload 编排器

金标：`w489_full_payload_gold.json`（O3 生产 venv 导出，5 只股票 × 完整 payload + 原始日K + 指数K）。
对拍方式：逐字段递归 diff，浮点容差 1e-6。

| 区 | 字段数 | 状态 |
|---|---|---|
| signal | 18 | ✅ diff=0 |
| resonance | 17 | ✅ diff=0 |
| main_wave | — | ✅ diff=0 |
| checklist8 | — | ✅ diff=0 |
| platform | — | ✅ diff=0 |
| vap_atr | — | ✅ diff=0 |
| technical（6 子块） | — | ✅ diff=0 |
| stage（含 detail） | — | ✅ diff=0 |
| candlestick（11 字段） | — | ✅ diff=0（本批新增） |
| 顶层 10 标量 | — | ✅ diff=0（本批新增） |
| patterns 4 大经典形态 | 7 字段 | ✅ diff=0（W491 本批新增） |
| chan 缠论结构（16 字段） | — | ⏳ 待移植 |

本批新增实现：
- `bars_fingerprint8`：SHA1 指纹前 8 位（对齐 `mystery.store.cache.bars_fingerprint`）
- `high_n` / `turnover_20` / `above_5w`：顶层派生字段
- `build_candlestick`：复用 `candlestick::detect_combo_patterns`，组装 daily/weekly/summary/focus/direction/n_hits
- **周线日期口径修复**：candlestick 周线用 W-FRI 日历日（休市也照打），其余区用最后交易日，二者不可混用

关键口径修正历史（前置批次）：
- 涨跌幅用 `pct_chg` 而非 close 反推（checklist8）
- 周/月重采样 W-FRI/ME，high=max/low=min/close=last/volume=sum（platform）
- VAP-ATR `k=None=>1.5`（breakout）
- bool 文本 `True/False`、errors 只取前 3 条、否决票含 `共振建议`（signal 详情）

### W491 四大经典形态原生化

新增 `mystery-core::patterns_classic`，纯函数移植 `mystery/core/patterns.py::PatternRecognition`：头肩 / 双重 / 三角 / 楔形 + 主要形态 / 形态置信度 / 详情。按 Python pipeline 顺序并入 `mystery.patterns`，与 W489 已实现的 adv 三函数合并。

关键口径：头肩 `tail(60)` 且双肩间距 `>5`；双重 `tail(40)` 且间距 `5..15`、价差 `<5%`；三角 `tail(30)` 波动率 `<15%` 且后半振幅收敛；楔形 `tail(25)` 最小二乘斜率对齐 `numpy.polyfit`，可靠性 `min(|hs-ls|*1000, 80)`。详见 `W491_四大经典形态原生化_自测交付.md`。

### W490 板块分析根因修复（生产热修）

现象：Web 报告详情 / Excel 无板块分析，股票所属板块"未知"。
根因链：`sync.py` 把 `is_primary` 写死 0 → 主行业查不到 → auto 关注板块解析空 → 日报无「行业板块」sheet → 板块分析全空。

修复：回填 5572 只股票主行业（14→5586）+ 修 `sync.py` 根因 + 重生成日报 + 回填 job17 payload。
验证：context API indexes 8 / sectors 30 / related 240 行；Web UI 公网截图 JS 错误 0。
详见 `W490_板块分析与所属板块缺失_根因修复报告.md`。

## 三、测试状态

- W489/W491 对拍测试：5 股 × (9 mystery 区 + candlestick + 10 顶层) 全部 diff=0（patterns 区 W491 本批纳入）
- 全量 `cargo test -p mystery-core`：14 个测试二进制全部 ok，0 failed（56 个测试）
- 全 workspace `cargo check --workspace`：通过（0 error，仅历史 warning）
- 本地 HEAD 与 GitHub origin/main 一致
- **GitHub Actions CI（Rust Build，run #47130883845，sha=bd0543a）：全部 success**
  - Test core（含 czsc 缠论原生封装 chan.rs）✓
  - Build server (native, x86_64) / Install trunk / Build web (wasm32) / Package / Upload artifact ✓
  - 后续纯文档提交 `31a4c83` 带 `[skip ci]`，不另起 CI；远端 HEAD 与该提交一致。
  - CI 链接：https://github.com/zengjuly/czsc_mi/actions/runs/47130883845
- 独立 gold 测试：candlestick_gold / patterns_adv_gold / indicators_gold / score_gold 等全绿

## 四、下一批计划

1. **去 sector_scan_panel.py 桥接**：把 `/api/sector/scan/stocks|top10|bg` 切到原生 analyze_payload + scan_table（最后一块 Python 桥接）。
2. **bs_flag/divergence 信号原生化**：czsc-core 的 `signals` 尚是 todo，当前由调用方透传；待 core 补齐或用 Rust 实现 MACD 背驰/买卖点信号后可去透传。
3. **六处 DESIGN_DOCUMENT.md 同步 + CI + O3 部署验证**。

## 五、铁律清单（贯穿全程）

1. 指数和板块代码不通用；板块/指数信息优先网络获取，tdx_local 兜底；行情走 tdx_api。
2. 网上能拿到板块信息就不用 tdx_local。
3. Excel 报告必须有板块分析。
4. 自选股支持持仓标记、子目录、搜索、排序筛选统计。
5. 板块和指数支持加入自选与观测条件。
6. 功能对齐、自测通过、六处设计文档一致、main 提交走 CI、O3 生产验证。

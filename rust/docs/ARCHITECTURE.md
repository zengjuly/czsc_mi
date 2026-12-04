# czsc_mi Rust 重构后架构图

> 版本：W508（2026-12-04）　目标：全量去 Python 桥接，功能对齐、自测通过、CI + O3 生产验证。
> 本图描述**重构后**目标架构（Rust workspace 三 crate + 生产基础设施）。
> W508 新增：下线最后一块 Python 桥接 `watchlist_panel.py`（11 活跃 handler 但 10 子命令已全原生），
> 删 `venv_python`/`watchlist_script` 死字段 + restart env，**`scripts/` 无 .py 业务脚本，全栈纯 Rust**。
> W506 新增：去除**最后一块活跃业务桥接** `market_detail_panel.py`——新增 `mystery-core::accumulation`
> （裸K线吸筹）+ `mystery-server::native_market_detail`（指数/板块研判编排），handler 切原生；
> 金标 4 指数+3 板块全字段 diff=0。**至此业务桥接全部下线**；W508 续将 watchlist 桥接也下线，
> `scripts/` 现无 .py 业务脚本。
> W505：下线 6 个已原生化的死桥接脚本（config/watch_rules/comment/stock_detail/
> report_context/analyze_live）+ 4 Rust 死函数 + 6 AppState 死字段，零功能变化。
> W504 新增：实时兜底三项精修——行业源（概念板块→`is_primary=1` 一级行业 + score/up）、
> financial（中文键→Python 小写键，修复前端展示空）、精度（turnover_20 round4 / macd.cross 空串），
> 并补 chip 筹码趋势 + 换手率 NULL 口径；对拍 234→8（96.6%），快照/bg/top10 路径零变化。
> W503 新增：`live_payload_ex(full_daily)` 参数化 + `live_payload_for_analyze`，个股分析实时兜底
> 去 `analyze_live_panel.py` 桥接（全量日K现算 + accum + sector enrich）。
> W502 新增：下线 `sector_scan_panel.py` 脚本本体 + Rust 侧 `run_sector_scan_script` 死代码，
> 板块扫描链路（stocks/top10/bg）全量去 Python 桥接。
> W501 新增：`wave3::evaluate_portfolio_from_rows` 编排层，bg/top10 落库前按当前扫描池逐票重算
> wave3 compact + wave3_portfolio summary，消除全市场快照口径残留（pool_size 5585→17）。
> W500 新增：vendor 上游 `czsc-signals`/`czsc-ta`/`czsc-signal-macros` 三 crate（MIT，同源生产
> `_native.abi3.so`），`native_signals` 原生计算 bs_flag/divergence，去 `chan_signals` 快照透传。

## 一、总体架构（C4 Container 视角）

```mermaid
flowchart TB
    subgraph 用户层
        U["用户浏览器 / 飞书"]
    end

    subgraph RustWorkspace["Rust Workspace（本仓）"]
        WEB["mystery-web<br/>Leptos + WASM<br/>13 功能页 / 71 API 消费"]
        SRV["mystery-server<br/>Axum + Tokio<br/>71 REST API / 鉴权 / 定时 / 桥接"]
        CORE["mystery-core<br/>纯计算内核（零 IO）<br/>18 模块"]
        WEB -->|HTTP JSON| SRV
        SRV -->|直接调用| CORE
    end

    subgraph 数据层
        SQL["sql_server.py :18610<br/>SQLite 只读查询层"]
        DB[("mystery_cache.db<br/>日K / 板块 / payload / job")]
        CACHE["watchlist.json<br/>watch_rules.json<br/>web_auth.json"]
        XLSX["output/*.xlsx<br/>日报 / 扫描报告"]
    end

    subgraph 外部数据源
        TDXAPI["tdx_api（行情）<br/>个股/指数/板块 K线"]
        TDXLOCAL["tdx_local（元数据）<br/>板块/指数清单"]
        NET["网络（同花顺/财报）<br/>板块信息优先 / 财务补齐"]
    end

    subgraph 生产基础设施
        NGINX["nginx<br/>静态 wasm + /reports/"]
        CRON["定时任务<br/>sync / daily / scan / minute-macd"]
        FEISHU["飞书机器人<br/>扫描/日报通知"]
        CI["GitHub Actions CI<br/>cargo test + clippy"]
    end

    U -->|HTTPS| NGINX
    NGINX --> WEB
    NGINX -->|/api/| SRV
    NGINX -->|/reports/| XLSX
    SRV -->|HTTP| SQL
    SQL --> DB
    SRV --> CACHE
    SRV --> XLSX
    CRON -->|写| DB
    CRON -->|写| XLSX
    CRON --> FEISHU
    SRV --> TDXAPI
    SRV --> TDXLOCAL
    SRV --> NET
    CI -.->|push main| SRV
```

## 二、mystery-core 计算内核（18 模块）

```mermaid
flowchart LR
    subgraph 数据输入
        BARS["裸日K Bar[]"] --> IND["indicators<br/>MA/MACD/RSI/量价/换手"]
    end

    subgraph 评分与信号
        IND --> SCORE["scoring<br/>年线滤网/多周期/评分"]
        SCORE --> SIG["scan_signals<br/>信号筛查"]
        SCORE --> NAT["native_analyze<br/>原生分析入口"]
    end

    subgraph 形态与结构
        IND --> CW["candlestick<br/>14 种K线组合"]
        IND --> PA["patterns_adv<br/>反包/缺口/低位地量"]
        IND --> PC["patterns_classic<br/>头肩/双重/三角/楔形"]
        IND --> CHAN["chan（czsc-core 1.0.2）<br/>分型/笔/中枢"]
        IND --> W3["wave3 / yearline_wave<br/>主升浪/年线波段"]
        IND --> PB["platform_breakthrough<br/>平台突破/VAP-ATR"]
    end

    subgraph 编排与展示
        SCORE --> AP["analyze_payload<br/>★完整 payload 编排器（W489）"]
        CW --> AP
        PA --> AP
        PC --> AP
        W3 --> AP
        PB --> AP
        AP --> DISP["display<br/>analyze_stage / analyze_breakout"]
        AP --> SEC["sector_strength<br/>板块强度"]
        AP --> WATCH["watch_eval<br/>观测条件"]
    end

    subgraph 指数/板块研判（W506）
        BARS --> ACC["accumulation<br/>裸K线吸筹研判"]
        SEC --> MKD["native_market_detail<br/>指数/板块研判编排（server 侧）"]
        ACC --> MKD
        CW --> MKD
    end

    AP ==>|"完整 AnalysisResult payload<br/>9 mystery 区 + 顶层字段"| OUT["输出 JSON"]
```

> **W509 动态检测口径**：观测条件动态标的（全部自选股 / 子目录）在**展示层与检测层统一**从
> `native_data::watchlist_items()` / `native_data::board_symbols_map()` 取数，逐字对齐 Python
> `watch_service._target_records`。修复前检测层误查 O3 不存在的 SQL `watchlist` 表，动态规则展开为 0；
> 修复后 O3 实测 `n_rules` 507 → 784（规则 12=257、13=10、2=10）。
>
> **W510 通知开关**：规则级 `notify` 在 SQL 中是整数 `1/0`，在 Python/手写规则中可能是 bool；
> `evaluate_all` 统一走 `rule_notify_enabled()`（`as_bool()` 或 `as_i64()==1`），
> 否则动态标的虽展开命中、飞书仍永不发送。O3 真实检测 `notified=3` 实证投递成功。
>
> **W511 通知标的名称**：`expand_target_records()` 按 symbol 从 `watchlist.json` 建 `name_by_symbol` 索引，
> board 子目录展开与静态标的空名均回填真实股票名（原先 board 分支写死空串导致飞书/Web 列表
> fallback 到规则名）。未知标的保留空串不臆造；通知正文与 Web `rows[].name` 共用同一展开记录。
>
> **W512 通知条件图标 + 表格**：`watch_eval::condition_icon` 按 `ok` + `op` 渲染
> ✅站上/金叉、❌跌破/死叉、⚪不成立；`marked_summary` 逐条件拼 `图标+简述`。
> `native_watch_check::evaluate_all` 逐命中标的收集 `(symbol, name, marked)`，
> `watch_table_lines` 产出飞书 post 富文本表格（表头 + 每标的一行 + 理由），
> `send_watch_table` 以 `msg_type=post` 投递；修复旧版 `last_summary` 错位。

## 三、scan_market 原生化进度（W489 编排器）

```mermaid
gantt
    title payload 编排器对拍进度（金标 5 股逐字段 diff=0）
    dateFormat X
    axisFormat %s
    section 已对拍通过
    main_wave / checklist8      :done, 1, 2
    platform / vap_atr          :done, 2, 3
    signal / resonance          :done, 3, 4
    technical / stage.detail    :done, 4, 5
    candlestick / 10顶层字段    :done, 5, 6
    section 已对拍通过（续）
    patterns 4大经典形态        :done, 6, 7
    chan 缠论结构16字段         :done, 7, 8
    买卖点/背驰信号原生化 W500      :done, 8, 9
    wave3组合引擎按池重算 W501      :done, 9, 10
    section 桥接原生化
    去 sector_scan_panel.py stocks/top10 :done, 9, 10
    去 sector_scan_panel.py bg           :done, 10, 11
    下线脚本本体+桥接死代码 W502         :done, 11, 12
    个股分析实时兜底原生化 W503          :done, 12, 13
    O3 生产验证                          :13, 14
```

## 三·B、板块扫描原生化（W498）

```mermaid
sequenceDiagram
    participant U as 用户
    participant W as mystery-web
    participant S as mystery-server
    participant N as native_scan（Rust）
    participant DB as sql_server :18610

    U->>W: 点击「分析板块成分股 Top10」
    W->>S: POST /api/sector/scan/top10 {code,name}
    S->>N: scan_top10_native(sql, code, name)
    N->>DB: 读 stock_sector_rel 前 10 只成分股
    loop 每只成分股
        N->>DB: 取最新 payload 快照（scan_results）
        Note over N: 快照缺失时用 assemble_payload 实时兜底
    end
    N->>DB: 写 scan_jobs + scan_results（sector:{name}）
    N-->>S: {ok,n,rows,job_id}（按 score 降序）
    S-->>W: JSON → Top10 表格
```

> W498 消除了 `stocks` / `top10` 两处 Python 进程调用；W499 进一步把 `bg` 后台全量扫描
> 也切到原生子进程模式，**至此 `sector_scan_panel.py` 三子命令全部无 Rust 调用者**。

**W499 bg 后台全量扫描（原生子进程模式）**：

```mermaid
sequenceDiagram
    participant U as 用户
    participant W as mystery-web
    participant S as mystery-server
    participant R as mystery-server --bg-sector（子进程）
    participant DB as sql_server :18610

    U->>W: 点击「后台扫描全部成分股」
    W->>S: POST /api/sector/scan/bg {code,name}
    S->>DB: log_task_start（running 台账）
    S->>R: systemd-run 拉起本二进制 --bg-sector code name task_id
    Note over S,R: 响应 engine=native-rust；--bg-task-id 供 stop 兜底
    R->>DB: 读全量成分股（ORDER BY is_primary DESC）
    loop 每只成分股（节流 5s/50 只写进度）
        R->>DB: 取全市场完整快照（scan_type='market'，include_detail=true）
        R->>DB: UPDATE bg_task_log 进度心跳（WHERE status='running'）
    end
    R->>DB: 写 scan_jobs + scan_results（limit_n=NULL）
    R->>DB: log_finish（done/error + job_id + n_results）
```

> **W501 已消除组合字段残留差异**：bg/top10 落库前调用
> `recompute_wave3_portfolio`（core `evaluate_portfolio_from_rows`），按当前扫描池
> 逐票重算 wave3 compact + wave3_portfolio summary（pool_size 从全市场 5585 纠正为
> 板块 17），与 Python `attach_wave3_to_results` 逐字段 diff=0。核心个股字段
> （mystery 9 区/chan/candlestick/score/advice 等）亦对拍 diff=0。

## 四、请求链路示例（扫描报告详情 · 板块分析）

```mermaid
sequenceDiagram
    participant U as 用户
    participant W as mystery-web (WASM)
    participant S as mystery-server
    participant N as native_report
    participant X as 日报 xlsx

    U->>W: 打开 ?scan_job=17
    W->>S: GET /api/scan/report-context?job_id=17
    S->>N: context(17)（spawn_blocking）
    N->>X: calamine 读「各大指数/行业板块/三振诊断」sheet
    X-->>N: 三区块表格
    N-->>S: {indexes, sectors, related, diag}
    S-->>W: JSON
    W->>W: 渲染板块分析区块（与 Excel 同源）
    W->>S: GET /api/scan/table?job_id=17
    S-->>W: 结果表（含「所属板块」列）
```

## 四·B、指数/板块研判原生化（W506）

```mermaid
sequenceDiagram
    participant U as 用户
    participant W as mystery-web
    participant S as mystery-server
    participant N as native_market_detail（Rust）
    participant C as mystery-core（accumulation/candlestick/sector_strength）
    participant DB as sql_server :18610

    U->>W: 打开指数/板块详情
    W->>S: GET /api/market/detail?kind=index\|sector&code=...
    S->>N: spawn_blocking(market_detail(...))
    alt kind=index
        N->>DB: 指数日K全量（stock_kline_data, db_code 归一）
    else kind=sector
        N->>DB: 板块指数K线全量（sector_kline, ths_ 归一）
        N->>DB: 成分股 + 个股K线 + 名称（Pearson topN）
    end
    N->>C: 裸K线吸筹 + 日/周K形态 + 板块强度分
    C-->>N: acc / candle_daily / candle_weekly / strength
    N-->>S: {ok, kind, code, data}（14/17 键，与 Python 金标 diff=0）
    S-->>W: JSON → 研判面板（年线/MA/形态/吸筹/相关股）
```

> W506 去除了最后一块活跃 Python 业务桥接。板块周K `resample("W-FRI")` 保留短周（含 1/2 根），
> 指数周K走 filtering，二者区分 `keep_short`；这是首轮 881101 周K形态 1 处差异的根因。

## 五、数据口径铁律（不可违背）

1. **指数和板块代码不通用**：板块/指数信息优先网络获取，tdx_local 兜底；行情一律走 tdx_api。
2. **板块主行业口径**：`stock_sector_rel` 中 881/884 行业板块 `is_primary=1`，885/886 概念板块 `=0`（W490 修复）。
3. **Excel 报告必须含板块分析**：日报须有「行业板块」sheet，Web 板块分析与其同源。
4. **涨跌幅口径**：取行情源 `pct_chg`，不可由 close 反推（checklist8 依赖）。
5. **周/月重采样**：pandas W-FRI / ME 口径，high=max / low=min / close=last / volume/amount/turnover=sum。
   - 注意：candlestick 周线日期用 W-FRI 日历日（休市也照打），其余区用最后交易日。
6. **自选自持**：自选股支持持仓标记、子目录、搜索、排序筛选统计；板块/指数支持加入自选与观测条件。

## 六、剩余 Rust 化清单

| 项 | 状态 | 说明 |
|---|---|---|
| 数据层 / API / CLI / 前端 / 定时 / 飞书 | ✅ 已 Rust 化 | 三 crate 承载，71 API |
| scan_market 纯计算模块 | ✅ 已完成 W241–W255 | 16 模块 |
| analyze_payload 编排器 9 区 + candlestick + 顶层 | ✅ W489/W491/W497 对拍通过 | 5 股 diff=0 |
| patterns 4 大经典形态 | ✅ W491 对拍通过 | 头肩/双重/三角/楔形，5 股 diff=0 |
| chan 缠论结构（16 字段） | ✅ W497 对拍通过 | czsc-core 1.0.2 `_extract` 等价，1d/1w×5 股 diff=0 |
| chan bs_flag/divergence 信号 | ✅ W500 对拍通过 | vendor czsc-signals 原生计算，5 股 × 2 freq × 2 字段与金标一致，去快照透传 |
| wave3/wave3_portfolio 组合引擎 | ✅ W501 对拍通过 | 按扫描池逐票重算 compact+summary，17 只池与 16 候选池逐字段 diff=0，O3 job28 pool_size=17 |
| sector_scan_panel.py stocks/top10 桥接 | ✅ W498 已去除 | 原生快照编排 + 写库，与个股详情同源 |
| sector_scan_panel.py bg 桥接 | ✅ W499 已去除 | `--bg-sector` 原生子进程 + 全市场完整快照 + 进度心跳 + 写库终态 |
| sector_scan_panel.py 整体 | ✅ W502 已下线 | 删脚本本体 + Rust 侧 `run_sector_scan_script` 死代码，板块扫描链路全量去 Python 桥接 |
| analyze_live 实时兜底 | ✅ W503/W504 已原生化 | 去 `analyze_live_panel.py` 子进程，全量日K现算 + accum + sector enrich + 三项精修（对拍 234→8） |
| market_detail 指数/板块研判 | ✅ W506 已原生化 | 去最后一块活跃桥接 `market_detail_panel.py`，裸K线吸筹 + 研判编排（年线/MA/形态/强度分/Pearson相关股），7 例金标 diff=0 |
| watchlist 自选股管理桥接 | ✅ W508 已原生化 | 11 活跃 handler 但 10 子命令已全原生（native_watchlist + native_tdx），Python 桥接为死代码，对拍 12/12 OK；删脚本 + 2 AppState 死字段 |
| 观测条件动态标的检测 | ✅ W509 已修复 | 检测层与展示层同源解析 `watchlist.json`/`tdx_boards.json`；修复误查 SQL 幽灵表导致动态规则零展开，O3 实测 784 行 |
| 观测通知标的名称 | ✅ W511 已修复 | board/静态标的按 symbol 回填真实股票名；飞书正文与 Web 列表同源，O3 本地捕获 3 条正文验证 |
| 观测通知条件图标/表格 | ✅ W512 已实现 | ✅站上金叉/❌跌破死叉/⚪不成立；飞书 post 表格逐标的一行，条件取自身求值，O3 捕获 3 条验证 |
| 后台扫描入口 launch_scan | ✅ W516 已切换 | `czsc-mi scan --report` → `mystery-server --bg-scan`，engine=native-rust，O3 Web API 实测非 Python |
| 扫描报告 Excel/HTML + 飞书通知 | ✅ W514 已原生化 | `native_scan_report` 4 sheet + 换手QA + scan 通道通知，job 专属命名不覆盖 cron 日报 |
| watchlist priority | ✅ W516 已原生化 | `native_watchlist::set_priority_rust` 直读写 watchlist.json，去 Python CLI |
| Python 业务桥接总数 | ✅ 100% 全部下线 | W508 后 `scripts/` 无 .py 业务脚本（仅 __pycache__ 非 git + _verify 对拍工具），**全栈纯 Rust** |
| 六处 DESIGN_DOCUMENT.md 一致 | ⏳ 待同步 | 提交前校验 |

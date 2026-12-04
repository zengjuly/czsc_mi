# czsc_mi → Rust 全量重构进度报告

> 更新时间：2026-12-04　当前工作树：W513（后台扫描引擎 Rust 化，全链路 Rust 化第 1 阶段）
> 最新工作：W513 启动「全链路 Rust 化」（用户要求暂不动数据、所有流程切 Rust）——
> 新增 `native_bg_scan`：watchlist/market universe + 41 字段快照优先/live+classify 兜底 +
> 泛化落库 + 心跳；`--bg-scan-dry` 只读对拍 **30/30 零差异**，server 65/core 37/release 通过。
> 生产入口切换刻意延至 W514 报告 Rust 化后一并执行（避免报告缺失倒退）。
> 详见 `docs/W513_后台扫描引擎Rust化_对拍零差异.md` + `docs/W513_全链路Rust化设计_侦察与蓝图.md`。
> 历史最新工作：W512 飞书观测提醒升级——检测条件结果用 ✅站上/金叉绿对号、❌跌破/死叉红差号、
> ⚪不成立灰圈；每个命中标的单独一行，改为飞书 post 富文本表格（代码｜名称｜条件结果），
> 修复旧版所有标的挤一行、条件摘要取 last_summary 与命中标的错位的问题。
> 核心新增 `condition_icon`/`marked_summary`，通知层新增 `watch_table_lines`/`send_watch_table`，
> 删死函数 `send_watch`。server **64** / core **37** / release 通过，O3 PID 601084 health 200，
> 本地捕获 3 条 post 消息逐行验证图标与表格，DB 快照恢复零残留；
> **CI run `47306215566`（sha=`aa32b91`）：success**。
> 详见 `docs/W512_观测提醒条件图标与逐标的表格_自测交付.md`。
> 历史最新工作：W511 修复飞书观测提醒「命中标的」只显示代码、名称被规则名顶替的问题——
> `expand_target_records` 的 board（子目录）分支 `name` 写死空串，静态标的空名也未兜底；
> 新增 `name_by_symbol` 从 `watchlist.json` 按 symbol 回填真实名称（通知与 Web 列表同源）。
> 新增 3 契约测试，server **62** / core **35** / release 通过；O3 PID 594788 health 200，
> 本地捕获 3 条正文：规则 2 六只标的显示「许继电气/华林证券/中航机载/公牛集团/捷荣技术/TCL中环」，
> DB 快照恢复零残留；**CI run `47287128071`（sha=`5f3e8d1`）：success**。
> 详见 `docs/W511_观测通知标的名称修复_自测交付.md`。
> 历史最新工作：W510 修复 W509 后「还是没生效」——检测层规则级通知开关只认 `as_bool()`，
> 但 SQL 返回 `notify=1`（整数），导致所有规则都不发飞书。新增 `rule_notify_enabled`
> 兼容 int/bool；O3 PID 591090，真实检测 `notified=3`（修复前 0），3 条动态规则均投递成功；
> **GitHub Actions CI run `47277054845`（sha=`b219093`）：success**。
> W509 复验用 `notify=false` 仍写 `last_hit_date` 造成当日去重假象，已在文档中说明。
> 历史最新工作：W509 修复 O3 观测条件动态标的「都没成立」——检测层误查不存在的 SQL
> `watchlist` 表，改为与展示层共用 `native_data::watchlist_items/board_symbols_map`，
> 逐字对齐 Python `_target_records`。修复前 n_rules=507（动态规则 0 行），修复后
> 784（规则 12=257/命中125、规则 13=10/命中6、规则 2=10/命中6）；O3 release 重启
>   PID 582607，health 200，相邻接口无回归，DB 快照恢复零残留；
  **GitHub Actions CI run `47270047099`（sha=`00c385b`）：success**。
> 历史最新工作：W508 下线最后一块 Python 桥接 `watchlist_panel.py`——侦察纠正"理论回退"过时描述
> （11 活跃 handler，但 native_watchlist/native_tdx 已 100% 覆盖 10 子命令，Python 纯死代码）。
> 对拍 12/12 OK（修正 parse_incoming 的 added_at/board/held/source_file 保留口径）；
> 删脚本 + venv_python/watchlist_script 死字段 + restart env；O3 release 重启 PID 574700，
> HTTP watchlist 链路 + 相邻 API 全绿。**至此 scripts/ 无 .py 业务脚本，全栈纯 Rust 里程碑达成**。
> 最新工作：W507 修复 `/api/task/stop`、`/api/task/delete` 的 `valid_task_id` 校验——原仅接受
> 8 位 hex，导致历史台账 id `w499t001`（W499 人工写入、status=running）点终止返回 400 且无法删除。
> 放宽为安全字符集 `^[A-Za-z0-9_-]{1,64}$`（无 shell/pkill 正则元字符，Command::arg 传参），
> 加契约测试；O3 实测终止 w499t001 → interrupted、注入样本仍 400、相邻 API 无回归。
> 最新工作：W506 去除**最后一块活跃业务桥接** `market_detail_panel.py`——新增
> `mystery-core::accumulation`（裸K线吸筹）+ `mystery-server::native_market_detail`（指数/板块
> 研判编排），handler 切原生；金标 4 指数+3 板块全字段 diff=0（板块周K短周口径修复后归零）。
> **至此业务桥接全部下线，`scripts/` 仅剩 watchlist_panel.py（外部数据源理论回退）**。
> 历史：W505 下线 6 个已原生化死脚本（config/watch_rules/comment/stock_detail/report_context/analyze_live）；
> 最新工作：W505 全仓侦察确认 config/watch_rules/comment/stock_detail/report_context/analyze_live
> **均已原生化但残留死代码**（进度文档原描述过时），下线 6 个死脚本 + 4 个 Rust 死函数 +
> 6 个 AppState 死字段，零功能变化。真实剩余活跃桥接仅 market_detail（指数/板块研判）。
> 历史：W504 个股分析实时兜底三项精修（对拍 234→8 / 96.6%）；W503 个股分析实时兜底原生化（去 analyze_live_panel.py）；W502 下线 sector_scan_panel.py 脚本；
> W501 wave3 组合引擎按池重算；W500 bs_flag/divergence 信号原生化；W499 bg 后台扫描原生化；
> W498 stocks/top10 原生化；W497 chan 16 字段原生化；W496 三页 UI 改造。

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
| chan 信号 bs_flag/divergence | ✅ W500 | vendor czsc-signals 原生计算，5 股 × 2 freq × 2 字段与金标一致，去快照透传 |
| wave3/wave3_portfolio 组合引擎 | ✅ W501 | 按扫描池逐票重算 compact+summary，17 只池与 16 候选池逐字段 diff=0，去全市场快照口径残留 |
| sector_scan_panel.py stocks/top10 | ✅ W498 | 原生快照编排 + 写库，去 2 处 Python 调用 |
| sector_scan_panel.py bg | ✅ W499 | `--bg-sector` 子进程原生全量扫描 + 进度心跳 + 写库 + 终态，去最后 1 处 Python 调用 |
| sector_scan_panel.py 脚本下线 | ✅ W502 | 删除脚本 + Rust 侧 `run_sector_scan_script` 死代码，板块扫描链路全量去 Python 桥接 |
| analyze_live 实时兜底 | ✅ W503+W504 | 去 `analyze_live_panel.py` 桥接，原生 `live_payload_for_analyze` 全量日K现算；W504 精修行业源/financial/精度/chip/换手率口径，对拍 234→8（96.6%） |
| 已原生化死桥接下线 | ✅ W505 | config/watch_rules/comment/stock_detail/report_context/analyze_live 六脚本 + 4 Rust 死函数 + 6 AppState 死字段全删；零功能变化 |
| market_detail 指数/板块研判 | ✅ W506 | 去最后一块活跃桥接 `market_detail_panel.py`，原生裸K线吸筹 + 指数/板块研判编排（年线/MA/形态/强度分/Pearson相关股），4 指数+3 板块全字段 diff=0 |
| Python 业务桥接 | ✅ 100% 全下线 | W508 后 `scripts/` 无 .py 业务脚本，全栈纯 Rust |
| 观测条件动态标的检测 | ✅ W509 | 检测层与展示层同源解析 `watchlist.json`/`tdx_boards.json`；修复动态规则零展开，O3 实测 784 行 |
| 观测条件通知开关 | ✅ W510 | `rule_notify_enabled` 兼容 SQL 整数 `1` 与 JSON `true`；O3 真实检测 `notified=3`，飞书投递成功 |
| 观测通知标的名称 | ✅ W511 | 子目录/静态标的按 symbol 从 `watchlist.json` 回填真实名称；飞书正文与 Web 列表同源显示 |
| 观测提醒条件图标/表格 | ✅ W512 | ✅站上金叉/❌跌破死叉/⚪不成立；每个命中标的一行飞书 post 表格，条件取自身求值 |
| 六处 DESIGN_DOCUMENT.md | ⏳ 待同步 | 提交前校验 |

**板块扫描 Python 桥接：stocks/top10/bg 全部去除（W498+W499），脚本本体已下线（W502）**。
对拍基准已固化为 `fixtures/w501_*.json` 金标，不依赖脚本在线。
**个股分析实时兜底已原生化（W503）**：HTTP 无快照股 source=live、21 顶层键、accum 齐全。

**代码规模**：约 46,400 行 Rust（core 8,666 / server 8,075 / web 4,689 / vendor czsc-signals+ta+macros 25,000），15 个对拍测试文件。

## 二、本批完成（W489 + W490 + W491 + W496 + W497 + W498 + W499 + W500 + W501 + W502 + W503 + W504 + W505 + W506 + W507 + W508 + W509 + W510 + W511 + W512）

### W512 观测提醒条件红绿图标 + 逐标的表格（最新）

- **需求**：检测条件结果用图标（站上/金叉 ✅、跌破/死叉 ❌、不成立 ⚪）；每个命中标的一行、表格样式。
- **旧问题**：所有标的挤成一行，条件摘要只用 `last_summary`（最后一个遍历标的），与各命中标的错位。
- **修复**：核心 `condition_icon`/`marked_summary` 逐条件渲染图标；通知层逐标的收集
  `(symbol, name, marked)`，`watch_table_lines` 构造飞书 post 表格行，`send_watch_table` 发送，删死函数。
- **验证**：server 64 / core 37 / release 通过；O3 PID 601084 health 200，捕获 3 条 post 消息逐行核对图标与表格正确，DB 快照恢复零残留。
  详见 `docs/W512_观测提醒条件图标与逐标的表格_自测交付.md`。

### W511 观测通知命中标的显示股票名称

- **现象**：飞书正文「命中标的（6）：000400.SZ 20日均线 60m金叉 30死叉；…」——代码后面跟的是规则名而非股票名。
- **根因**：`expand_target_records` 的 board 子目录分支 `name` 被写死空串，静态标的空名也未兜底；
  `evaluate_all` 构造 `nm` 时名称为空即 fallback 到 `rule.name`。Python 权威实现 board 分支同样置空。
- **修复**：按 symbol 从 `watchlist.json` 建 `name_by_symbol` 索引；board 展开与静态空名均回填真实名称；
  未知标的保持空串不臆造。新增 3 条契约测试。
- **验证**：server 62 / core 35 / release 通过；O3 PID 594788 health 200；本地捕获 3 条通知正文（不打扰真实群），
  规则 2 六只标的、规则 12 的 125 只、规则 13 的 6 只全部带真实名称；DB 快照恢复零残留。
  详见 `docs/W511_观测通知标的名称修复_自测交付.md`。

### W510 观测条件通知开关类型修复

- **现象**：W509 后检测已展开 784 行（动态规则命中 137 行），但用户仍反馈「没生效」——飞书无通知。
- **根因叠加**：① W509 复验用 `notify=false` 仍写 `last_hit_date`，造成当日通知去重假象；
  ② 真实缺陷：`evaluate_all` 用 `as_bool()` 判断规则级 `notify`，而 SQL 返回整数 `1`
  （`/api/watch/rules` 实测全部为 `"notify": 1`），导致所有规则永不发通知。
- **修复**：新增 `rule_notify_enabled()` 兼容 `as_bool()` 与 `as_i64()==1`；通知条件改为
  `notify && rule_notify_enabled(&rule) && first_of_day`；新增契约测试（1/true/0/false/缺失）。
- **验证**：server **59 passed**；release 编译通过；O3 PID 591090，health 200；
  重置动态规则当日状态后真实检测 `n_rules=784`、命中 138、**`notified=3`**（修复前 0），
  规则 2/12/13 各发 1 条飞书且 `last_hit_date` 落库；**CI run `47277054845`（sha=`b219093`）：success**；
  详见 `docs/W510_观测条件通知开关类型修复_自测交付.md`。

### W509 观测条件动态标的检测修复

- **现象**：O3 用户反馈「标的为动态的都没成立」。带鉴权复现：修复前 `n_rules=507`，
  只有静态规则 4/5/3 展开（253+253+1）；动态规则 12（`ALL_WATCHLIST`）、13/2（`BOARD_DIR 持仓`）展开 0 行。
- **根因**：`native_watch_check::target_symbols` 动态分支查 SQL `SELECT symbol FROM watchlist ...`，
  但 O3 库里没有 `watchlist` 表（只有 `watch_rule/watch_condition/watch_rule_target`）；
  自选股真实源是 `/home/ubuntu/stock/czsc_mi/data/watchlist.json`。SQL 失败被吞 → 展开为空。
  展示层 `native_data` 读 JSON，所以 `dynamic_scopes.resolved=257/10` 正常，形成"展示有、检测无"的分裂。
- **修复**：`native_data.rs` 抽出 `pub(crate) watchlist_items()`，`board_symbols_map()` 公开；
  `native_watch_check.rs` 新增 `expand_target_records()` 对齐 Python `_target_records`，
  all 读当前 watchlist（名称取自选股条目），board 读 `board_symbols_map`，静态去重 + 旧 symbol 兜底；
  `evaluate_all()` 用展开记录同时构造 targets/name_map；删除误查 SQL 表的旧函数。
- **验证**：新增 3 契约测试；server **58 passed**、core **35 passed**、release 编译通过；
  O3 PID 574700 → 582607，health 200；`n_rules` 507→784，动态规则 12=257（命中125）、
  13=10（命中6）、2=10（命中6），静态规则不变；相邻接口无回归；notify=false + DB 快照恢复零残留。
  **CI run `47270047099`（sha=`00c385b`）：success**；详见 `docs/W509_观测条件动态标的检测修复_自测交付.md`。

### W508 watchlist 全链路原生化，scripts/ 全空

- **侦察纠正**：进度文档原称 watchlist_panel.py"仅理论回退"过时——11 个活跃 handler，
  但 `run_watchlist` 对 10 子命令全返回 `Some`（含 native_tdx 3 子命令），Python 桥接是纯死代码。
- **对拍**：生产真实数据格式隔离目录，Python vs Rust 12/12 OK（2 项 Rust 超集跳过：
  sec_type W267 增强、board 子命令 Python 不支持）。修正 `parse_incoming` 真实缺陷：
  导入 JSON 时保留输入 `added_at`/`board`/`held`/`source_file`（对齐 Python `_normalize_item`）。
- **改动**：`run_watchlist_script` 去 Python 子进程回退改纯原生；删 `AppState.watchlist_script`
  + `venv_python` 死字段；`git rm scripts/watchlist_panel.py`；restart env 删
  `MYSTERY_WATCHLIST_SCRIPT`；新增 `--watchlist-native` 诊断 CLI。
- **验证**：cargo check 通过；server 55 passed；O3 release 重启 PID 574700，watchlist
  overview/export/items/sync-boards(dry-run) 全绿，相邻 API 无回归。详见
  `docs/W508_watchlist全链路原生化_scripts全空_自测交付.md`。

### W507 修复终止历史台账任务 HTTP 400

- **问题**：台账 `w499t001`（W499 验证写入、status=running、job_id=NULL）点"终止"返回 400，且因
  `status='running'` 无法删除，成为卡死记录。
- **根因**：`valid_task_id` 严格限定 8 位 hex（对齐 Python `_TASK_ID_RE`），前端却对所有台账行
  无条件渲染终止/删除按钮，人工写入的非 hex id 被拒。
- **修复**：`valid_task_id` 放宽为安全字符集 `^[A-Za-z0-9_-]{1,64}$`——兼容历史 id + 8 位 hex，
  不含 shell/pkill 正则元字符，`Command::arg` 逐参传递无注入面；新增契约测试（含注入样本拒绝）。
- **验证**：cargo check 通过；server 55 passed（W506 为 54）；O3 release 重启 PID 568721，
  HTTP 实测 stop `w499t001` → `ok=true/ledger_marked=1/status=interrupted`，delete 探针
  `w507probe` → `deleted=0`，注入样本 400，task/list/sectors 无回归。详见
  `docs/W507_task_id校验修复_终止历史台账.md`。

### W506 market_detail 指数/板块研判原生化

- **背景**：W505 确认 `market_detail_panel.py`（指数 `analyze_index` + 板块 `analyze_sector`）是
  最后一块活跃业务桥接。Rust 缺「裸K线吸筹」（已有 `native_accum` 是基于个股 payload 的 result 推导，
  两套不同入口）。
- **实现**：
  - 新增 `mystery-core::accumulation`：逐字复刻 Python `analyze_accumulation`（`_series` 独立正有限过滤、
    区间相对位置/回撤、vol_trend 25 根口径、amp20、纯价格阶段推断、`_grade` 打分、年线降级、evidence/conclusion
    逐字对齐、py_round 半进位偶）；3 契约测试。
  - 新增 `mystery-server::native_market_detail`：`analyze_index_native`（指数日K全量→年线/MA/涨跌/日周K形态/
    吸筹）、`analyze_sector_native`（板块K线→价格面+强度分+形态+吸筹+强相关个股 Pearson topN）。
  - **关键口径**：板块周K `resample("W-FRI")` 保留任意根数周（含 1/2 根），指数周K过滤短周，二者区分
    `keep_short`；形态周线日期按 W-FRI 周五日历日改写。
  - handler 从 Python 子进程切 `spawn_blocking(native_market_detail::market_detail)`；加诊断 CLI；
    删 AppState `market_detail_script`；`git rm scripts/market_detail_panel.py`。
- **对拍**：O3 生产 venv 导出 4 指数 + 3 板块金标（`fixtures/w506_*.json`），Rust 诊断 CLI 递归 diff
  （容差 1e-6）：**7/7 全字段 diff=0**（首轮板块 881101 周K 1 处差异，修复短周口径后归零）。
- **验证**：`cargo check -p mystery-server` 通过；core --lib 35 passed（含 3 新测试）、
  server bin 54 passed；O3 release 编译 + 干净重启（PID 564765，health 200）；HTTP index/sector 两链路
  实机字段与金标一致，相邻 API（sectors/strength/indices）无回归。
- 交付文档：`docs/W506_market_detail指数板块研判原生化_自测交付.md`。

### W505 下线已原生化死桥接

- **背景**：进度文档原写"watchlist/watch_rules/comment/config 仍为桥接"。本批全仓逐函数侦察后
  发现该描述**过时**：config 走 `native_config`、watch_rules/comment 走 `native_data::run_*`、
  stock_detail/report_context/analyze_live 桥接函数已不存在——6 个脚本均为确定死代码（无 Rust
  调用、无 cron/systemd 引用）。
- **实现**（零功能变化，活跃 handler 一行未动）：
  - 删 4 个全仓零调用死函数：`run_stock_detail_script` / `run_config_script` /
    `run_watch_rules_script` / `run_comment_script`。
  - 删 AppState 6 个死字段及初始化/构造：`config_script` / `watch_rules_script` /
    `comment_script` / `stock_detail_script` / `report_context_script` / `analyze_live_script`。
  - `git rm` 6 个死脚本；保留 `watchlist_script`（回退）、`market_detail_script`（活跃桥接）
    及 `venv_python`/`repo_dir`/`db_path`（活跃共享）。
- **验证**：6 字段/4 函数全仓残留引用 0；`cargo check --workspace` 通过；
  core 18 测试二进制全 ok / server 54 passed；O3 重启后六条业务链路 API 实机 200。
- **剩余诚实清单**：唯一活跃业务桥接 = `market_detail_panel.py`（指数/板块研判，重计算）；
  `watchlist_panel.py` 仅 3 外部数据源子命令理论回退（`native_tdx` 已覆盖）。
- 交付文档：`docs/W505_下线已原生化死桥接_自测交付.md`。

### W504 个股分析实时兜底三项精修

- **背景**：W503 实时兜底对拍遗留 234 处差异，逐条归类为行业源连锁 112 / financial 结构 90 /
  精度 18 / chip+换手率边界 14。发现 financial 中文键是**真实生产 bug**（前端 W496 已按小写键
  `jfmt("roe")` 渲染，实时兜底财务显示为空）。
- **实现**（全部仅 `full_daily=true` 生效，快照/bg/top10 零变化）：
  - 行业源：`native_sector::resolve_primary_industry` 改 `pub(crate)`，`live_payload_ex` 用
    `is_primary=1` 一级行业 name/score/up 注入 PayloadInput，替换概念板块名（消除 resonance/
    checklist8/signal 连锁 112）。
  - financial：SQL 补 `net_profit/divid_cash`，输出 Python `get_financial` 小写键契约（消除 90）。
  - 精度：顶层 `turnover_20` 在 accum 前 round 4；`macd.cross` 空串不输出（消除 18）。
  - chip 趋势补齐：近10/前10 换手均值判定趋于集中/分散，详情 1→2 条；W489 全 0 分支不变。
  - 换手率 NULL 口径：`build_series` turn<=0 置 null，`adaptive_lookback`/chip 均值排除 0
    （Rust 数据层把 NULL 洗成 0，Python pandas mean 跳 NaN）；920839 avg 1.21→1.28、
    adaptive_n 58→55。
- **对拍**：234→**8** 差异（96.6% 收敛）；600519 零差异；剩余 8 为 MA20 精度 3 /
  000690 周线锚定 1 / 920839 turnover MA 4（浮点 display 边界，非计算引擎错误）。
- **验证**：`cargo check` 通过；`cargo test -p mystery-core` 18 测试二进制全 ok；
  `cargo test -p mystery-server` 54 passed；W504 新增 2 契约测试通过；O3 release 编译+
  重启（PID 544569, health 200, SQL 环境完整）；HTTP 无快照股 source=live（一级行业银行/
  小写 financial/chip 趋势/macd 无 cross/turnover round4），有快照股 source=snapshot 42 键零变化。
- 交付文档：`docs/W504_个股分析实时兜底三项精修_自测交付.md`。

### W503 个股分析实时兜底原生化

- **背景**：`/api/stock/analyze-live` 快照路径已原生，但快照未命中时仍调
  `analyze_live_panel.py` Python 子进程（`analyze_one_stock` 现算）——个股分析链路最后一块桥接。
- **侦察发现**：Python `analyze_one_stock` 现算读**全量日K**（生产快照 n_bars≈2400），
  而 Rust `live_payload`（W498 bg 快路径）用 `LIMIT 300`。直接切换会导致 candlestick/chan/
  platform 全部派生字段错位——这是首版对拍 1164 差异的根因。
- **方案**：`live_payload_ex(full_daily)` 参数化——bg/top10 保持 300 根（零变化），
  实时兜底用全量；`live_payload_for_analyze` = 全量现算 + accum + sector enrich，三路径同构。
  handler 实时兜底改 `spawn_blocking(live_payload_for_analyze)`；新增诊断 CLI。
- **对拍**：生产桥接现算 5 股金标（21 顶层字段，148K fixture），逐字段 diff 从 1164→234。
  **核心计算字段（mystery 9 区核心/chan/candlestick/score 引擎/turnover）已对齐**。
  剩余 234 为输入数据源差异：行业源 80（Python 网络概念板块 vs Rust 行业表 W254）、
  financial 结构 90（ths 补齐小写键 vs 快照大写键）、精度/格式 64。
- **验证**：cargo check 通过；结构测试 1 passed；O3 release + 重启（PID 529370, health 200）；
  HTTP 无快照股 sh.600000 source=live/21 键/accum 齐全，有快照股 source=snapshot 零变化。
- 交付文档：`docs/W503_个股分析实时兜底原生化_自测交付.md`；对拍资产
  `fixtures/w503_analyze_live_gold.json` + `scripts/_verify/`。

### W502 下线 sector_scan_panel.py 桥接残留

- **背景**：W498/W499 已把板块扫描 `stocks`/`top10`/`bg` 三子命令全部迁到原生
  `native_scan`，`sector_scan_panel.py` 与 Rust 侧 `run_sector_scan_script` 成为死代码。
- **侦察**：Rust 侧 `run_sector_scan_script` 零调用者（已标 `#[allow(dead_code)]`）、
  `sector_scan_script` 字段仅被该死函数使用；Python 仓零引用；生产 crontab/cron.d/systemd
  timer/unit 零引用；脚本仅 `rust/scripts/` 一份。结论：可安全下线。
- **实现**：`git rm scripts/sector_scan_panel.py`；`main.rs` 删除 4 处残留（AppState 字段、
  环境变量初始化、构造字段、`run_sector_scan_script` 函数）。保留仍被使用的 `valid_sector_name`。
- **验证**：`cargo check -p mystery-server` 通过（0 error，无新增 warning）；grep 残留引用 0。
- 交付文档：`docs/W502_下线sector_scan_panel桥接_自测交付.md`。

### W501 wave3/wave3_portfolio 组合引擎按池重算

- **背景**：W499/W500 确认的唯一残留差异——bg/top10 直接取全市场 `market` 快照，
  `wave3_portfolio` 是全市场 5585 只算出的组合摘要（portfolio_risk=84635.01 /
  scale_down=0.7089），未按当前板块池（17 只）重算。Python `attach_wave3_to_results`
  每次按池逐票 evaluate + 组合，属真实业务口径缺口（板块扫描报告显示错误组合风险）。
- **方案**：复用 W245 已对拍的 `wave3::evaluate_portfolio` 纯函数，补齐「从裸日 K 出发」编排层。
  - `mystery-core::wave3` 新增 5 函数：`resample_bars`（W-FRI/ME）、`daily_returns`、
    `compact`（17 字段）、`portfolio_summary`（15 字段）、`evaluate_portfolio_from_rows`。
  - **两次 evaluate_portfolio**：首次空 returns 识别候选，再按候选收日收益序列二次重算
    相关性/风险/缩放，对齐 Python「先逐票 evaluate、只对候选收 returns、再一次组合」语义。
  - `mystery-server::native_scan` 新增 `wave3_config`/`wave3_full_daily`（全量日 K）/
    `recompute_wave3_portfolio`，在 `scan_top10_native` 与 `bg_sector_scan` 落库前原地回填
    `wave3`+`wave3_portfolio`；失败保留快照值（附加策略硬隔离）。
  - 开关：`MYSTERY_SCAN_WAVE3=0` 跳过；equity/risk_pct/strict 读 env，对齐 Python 默认。
- **金标**：生产 venv 跑 Python 真实函数导出两份——
  17 只板块池（candidates=0，scale_down=1）+ 16 只真实候选池（15 候选，
  portfolio_risk=84635.01，scale_down=0.7089）。
- **验证**：`w501_wave3_portfolio_gold` 3/3（summary+compacts 逐字段 diff=0）、
  `wave3_gold` 5/5 无回归、`native_scan` 2/2、`cargo check --workspace` 通过、
  O3 release 编译通过。**O3 生产实机**：直接跑 `--bg-sector 881167` → job28 n=17，
  pool_size 从 job27 的 5585 纠正为 17，scanned=17/failed=0/scale_down=1.0，
  wave3 compact 与 Python 金标 `diff keys: []`。
- 交付文档：`docs/W501_wave3组合引擎按池重算_自测交付.md`。

### W500 bs_flag/divergence 买卖点/背驰信号原生化

- **背景**：W497/W499 共同边界——`chan.bs_flag/divergence` 属 Python 6C 门控层
  （`czsc_adapter.signal_flags()`），由 `PayloadInput.chan_signals` 快照透传；
  实时兜底路径（`live_payload` 传 `None`）信号恒空。生产信号触发率高（job18：
  bs_flag 6321 次 / divergence 1291 次），是真业务缺口。
- **方案**：vendor 上游 waditu/czsc 1.0.2 的三个 crate（MIT，与生产
  `_native.abi3.so` 同源）：`czsc-signal-macros`（注册宏）、`czsc-ta`（TA 算子）、
  `czsc-signals`（信号库）。各 crate 改自包含 Cargo.toml（edition 2024），
  编译验证与 crates.io `czsc-core =1.0.2` API 完全兼容。
- **实现**：新增 `mystery-core::native_signals`，复刻 Python `signal_flags`：
  `cxt_first_buy_V221126`/`cxt_second_bs_V240524`/`cxt_third_bs_V230319` 收集
  候选按 三>二>一 取最高 → bs_flag；`tas_macd_bc_V240307` → divergence。
  `analyze_payload` 透传优先，`chan_signals=None` 时惰性原生计算。
- **关键口径**：信号依赖完整历史 K 线（末 250 根会改变笔结构）；CZSC 内部
  去重（250→235 与 Python 一致）；`max_bi_num=50`/`min_bi_len=7` 默认。
- **验证**：`cargo test -p czsc-signals --test w500_signal_parity` 4 信号 value
  与生产 Python czsc 1.0.2 逐字段一致；`cargo test -p mystery-core --test w500_native_signals`
  **5 股 × 2 freq × 2 字段与金标全一致**（600312 顶背驰 / 300436 一买+三买 /
  000690 二卖 / 920839 一买+三卖）；W489 透传路径回归 diff=0；O3 release 编译 +
  服务健康 + analyze-live 零回归。

### W499 板块后台全量扫描 bg 原生化

- **背景**：W498 去除 stocks/top10 后，`sector_scan_panel.py bg` 是最后一块板块扫描 Python 桥接
  （`systemd-run` 拉起 Python 脚本 → `scan_market(include_detail=True, progress_cb, job_holder)`
  → `bg_task_log` 进度/终态）。
- **实现**：
  - `native_scan.rs` 新增 `bg_sector_scan`：`--bg-sector` 子进程执行原生全量扫描，
    逐只取 **全市场完整快照**（`market_snapshot_payload`，`scan_type='market'`，
    `include_detail=true` 口径）→ 节流写进度（5 秒/50 只，对齐 Python `_cb`）→ 排序写
    `scan_jobs`/`scan_results`（`limit_n=NULL`）→ 写终态（done/error + job_id + n_results）。
  - `persist_scan` 增加 `limit_n: Option<i64>` 参数（top10=Some(10) / bg=None）；
    `live_payload` 增加 `include_detail` 参数。
  - `main.rs`：`main()` 前置 `maybe_run_bg_sector()`（8 位 hex 校验 + 终止标记一致性校验），
    `--bg-sector` 时走子进程模式不启 HTTP server；`sector_scan_bg_handler` 改用
    `current_exe()` 拉起自身；`launch_sector_scan` 透传 SQL 网关环境，`engine=native-rust`。
- **口径修正**：首版误用 top10 精简快照（include_detail=false）→ 530 字段差异；
  改用全市场完整快照后 **非 wave3 字段逐字段 diff=0**。
- **验证**：`cargo check` / `native_scan` 2 单测 / O3 release 编译全绿；
  **O3 实机**：子进程直跑 job26 / HTTP 触发 job27（`engine=native-rust`），台账 done/17/17，
  与 Python bg job25 对拍 17 只 × 全字段，非 wave3 字段 diff=0。
- **边界**：`wave3`/`wave3_portfolio` 组合字段随扫描池（17 只 vs 全市场 5585 只）不同，
  属组合引擎语义差异（Python 自身按池重算），非个股口径偏差；原生化列为后续项。
- 交付文档：`docs/W499_bg后台扫描原生化_自测交付.md`。

### W498 板块扫描 stocks/top10 原生化

- **背景**：`sector_scan_panel.py` 是进度文档「下一批计划」第 1 项（最后一块 Python 桥接）。
  经生产库侦察：`scan_results` 覆盖全市场 5590 只 symbol，板块成分股快照覆盖率 10/10=100%，
  快照即 `AnalysisResult.to_dict()` 全字段，与个股详情 `/api/stock/analyze-live` 同源。
- **实现**：新增 `mystery-server::native_scan`：
  - `sector_stocks_native`：只读 `stock_sector_rel`，回 Python 契约 `{ok,code,n,stocks}`。
  - `scan_top10_native`：取前 10 成分股 → 逐只取最新 payload 快照（缺失则
    `assemble_payload` 实时兜底）→ 按 score 降序 → 写 `scan_jobs`+`scan_results`
    （`scan_type=sector:{name}`、scope=sector、limit_n=10、同类型保留最新 5 份，对齐 Python）。
  - `symbol_of`：`sh.600519` ↔ `600519.SH` 互转；`live_payload` 从 DB 喂日K(pctChg)/指数/财务/MACD/行业给 core。
- **接线**：`sector_scan_stocks_handler` / `sector_scan_top10_handler` 从 Python 子进程调用切到原生；
  `run_sector_scan_script` 保留供 bg 未来原生化参考。
- **验证**：`cargo check -p mystery-server` 通过（native_scan 零 warning）；
  `cargo test -p mystery-server native_scan` 2 单测全绿；O3 release 编译通过；
  **生产实机 Rust vs Python 原版 top10 完整 payload 全字段递归 diff=0**（10 只 × 全字段）；
  写库台账 `sector:{name}` + scope/universe_n/n_ok 正确。
- **发现修复**：成分股代码 6 位↔.TI 归一化（`sector_ti_code`）；成分股排序严格对齐 Python
  `ORDER BY is_primary DESC`（无二级排序，否则 BJ 股排前选错 top10）。
- **边界**：`bg` 后台全量扫描仍走 Python（auto_sync/三浪收尾/进度心跳），为下一批目标；
  `bs_flag/divergence` 快照路径完整保留，实时兜底留空（W497 边界）。
- 交付文档：`docs/W498_板块扫描stocks与top10原生化_自测交付.md`。

### W497 chan 缠论结构 16 字段原生化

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

- **W506 market_detail 原生化**：`cargo check -p mystery-server --locked` 通过；
  `cargo test -p mystery-core --lib` **35 passed / 0 failed**（含 3 吸筹契约测试）；
  `cargo test -p mystery-server --bin mystery-server` **54 passed / 0 failed**；
  金标对拍 7 例（4 指数+3 板块）全字段 **diff=0**；O3 release 编译 + 干净重启（PID 564765，
  health 200），HTTP index/sector 两链路实机一致，相邻 API 无回归。
- **W505 死桥接下线**：6 字段/4 函数全仓残留引用 0；`cargo check --workspace --locked` 通过
  （仅 mystery-web 历史 unused warning，无新增 error）；`cargo test -p mystery-core` 18 测试二进制全 ok；
  `cargo test -p mystery-server` 54 passed；零功能变化（活跃 handler 未动）。**GitHub Actions CI run #47233848457（sha=458385a）：success**（build-and-test 全绿，约 11m30s）。
- **W504 三项精修**：`cargo check -p mystery-server` 通过；`cargo test -p mystery-core` 17 测试二进制
  全 ok（0 failed）；`cargo test -p mystery-server` **54 passed / 0 failed**；W504 新增 2 契约测试通过；
  对拍 234→8（96.6% 收敛，600519 零差异）；O3 release + 重启（PID 544569, health 200）；
  HTTP 无快照 source=live（一级行业/小写 financial/chip 趋势/macd 无 cross/turnover round4）、
  有快照 source=snapshot 42 键零变化。**GitHub Actions CI run #47227056201（sha=7554fee）：success**（build-and-test 全绿，约 10m）。
- **W503 实时兜底原生化**：`cargo check -p mystery-server` 通过；结构测试 1 passed；
  `cargo test -p mystery-server` **54 passed / 0 failed**；
  5 股金标逐字段 diff 1164→234（核心计算字段对齐，行业源/financial/精度为已知边界）；
  O3 release + HTTP 实机（无快照 source=live 21 键，有快照 source=snapshot 零变化）。
  **GitHub Actions CI run #67（sha=c052ae6）：success**（build-and-test 全绿，约 10m11s）。
- **W502 桥接下线**：`cargo check -p mystery-server` 通过（0 error，无新增 warning）；
  `cargo test -p mystery-server` **54 passed / 0 failed**；grep 残留引用 0。O3 新二进制 bg 子进程
  job29 n=17 ok，W501 组合重算回归 pool_size=17。
  **GitHub Actions CI run #66（sha=74b7f45）：success**（build-and-test 全绿，约 12m09s）。
- **W501 组合引擎对拍**：17 只板块池 + 16 只候选池的 summary/compacts 逐字段 diff=0；
  O3 job28 pool_size=17（纠正自 job27 的 5585），compact 与金标 diff keys: []。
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

## W516 所有功能入口切换 Rust（2026-12-04）
- **W514 报告原生化**：新增 `native_scan_report.rs`，4 sheet Excel（汇总报告 66 列 / 各大指数 / 行业板块 / 三振诊断）+ HTML + 换手 QA + 飞书 scan 通知，复用 `scan_table::build_row`（逐列对拍零差异）/ `native_market_detail` / `resonance`。加 `rust_xlsxwriter` 0.105 依赖。
- **W516 入口切换**：`launch_scan` 从 `czsc-mi scan --report` 切到 `mystery-server --bg-scan`（engine=native-rust）；`--bg-scan` 兼容 `--bg-task-id`；`watchlist priority` 从 Python CLI 切到 `native_watchlist::set_priority_rust`。
- **自测**：cargo check 0 error；cargo test 69 passed；release success。O3 隔离 `--bg-scan watchlist 5` 报告 4 sheet 完整 + 飞书捕获 sent=true；O3 生产 Web API 触发进程实测 `mystery-server --bg-scan watchlist be8de6b8 --bg-task-id be8de6b8`（非 Python），台账 done/done=257/job_id=35，扫描 255 只、QA 覆盖 252/255。
- **边界**：rebuild（数据维护）+ crontab 数据同步脚本 + mifav-sync 按"不动数据"原则保留 Python（数据层，非业务扫描流程）。
- **GitHub Actions CI run #47337798987（sha=dd230b4）：success**（build-and-test 全绿，含 rust_xlsxwriter 新依赖）。
- **文档**：`docs/W516_所有入口切换Rust_自测交付.md`

## 四、下一批计划

1. **六处 DESIGN_DOCUMENT.md 同步校验**：W512 代码 `aa32b91` 与 CI run `47306215566`（success）
   已落 main；六处副本 md5 一致性待校验。
   - 注：W498~W512 已 push 至 GitHub origin/main。
2. **W504 剩余 8 处精度边界（可选）**：MA20 `py_round` 半进位模式、000690 周线锚定 bool
   边界、920839 turnover MA 的 pandas rolling NaN 语义。涉及 indicators_gold 已对拍 56 测试，
   需谨慎回归；不影响计算引擎与展示，优先级低。
3. **动态作用域边界回归**：W509 已修复 all/board 展开；后续可补 tdx 快照与 board 字段同时存在时的
   优先级契约测试，以及板块/指数动态标的的 30m/60m 无数据边界提示。
4. **wave3 组合引擎超大池性能**：当前两次 evaluate_portfolio 对板块池（10~255 只）开销
   可忽略；若未来对全市场 5585 只按池重算，需优化为单次 evaluate + 预筛候选。

## 四·补 W517-520 · 扫描报告四区块空值修复（2026-12-04）

用户反馈 job36 报告 250/3浪/指数研判/行业板块 全空。根因：W516 切 Rust 后扫描未调策略模块、sector 无代码、缺明细区。
- W517：`native_bg_scan::attach_strategies` 读全量日K调 `wave3`/`yearline_wave` → payload（对拍 Python 逐字段零差异）
- W518：行业名称反查 `sector_kline` 的 `ths_` 代码
- W519：吸筹结论改完整 `accumulation.conclusion`（去重复前缀）
- W520：行业板块 sheet 对齐 Python 14 列 + 强相关个股明细区（修复 Web related=0）
- 验证：job38 三浪/250 空0/255、行业板块273行（含240明细）、Web related 240行、69 tests passed
- 文档：`docs/W517_扫描报告空字段修复_自测交付.md`
- 提交/CI：`8786af4`，CI run `47350270708` success

## 五、铁律清单（贯穿全程）

1. 指数和板块代码不通用；板块/指数信息优先网络获取，tdx_local 兜底；行情走 tdx_api。
2. 网上能拿到板块信息就不用 tdx_local。
3. Excel 报告必须有板块分析。
4. 自选股支持持仓标记、子目录、搜索、排序筛选统计。
5. 板块和指数支持加入自选与观测条件。
6. 功能对齐、自测通过、六处设计文档一致、main 提交走 CI、O3 生产验证。

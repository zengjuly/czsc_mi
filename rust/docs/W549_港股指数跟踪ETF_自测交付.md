# W549 港股指数跟踪（ETF 行情驱动）自测交付

## 一、需求

增加一个港股指数跟踪，用对应 ETF 的行情驱动，例如用 `159742` 跟踪恒生科技指数；支持加入自选股、加入观测条件检测列表。

## 二、现状诊断

| 环节 | 现状 | 缺口 |
|---|---|---|
| 大盘指数页 `/api/indices` | 8 只 A 股宽基硬编码 | 无港股指数 |
| 统一搜索 `/api/search/all` | 个股 / 8 指数 / 板块 | 无 ETF 分支，`kind` 无 `etf` |
| 标的类型 `detect_kind` / `symbol_kind` | stock / index / sector | ETF（15/51/56/58 段）被当个股 |
| 生产库 | 无 159742 基础信息与 K 线 | 需接入行情数据 |
| 自选 / 条件检测 | `sec_type` 白名单已含 `etf` | 前端联想选不到 ETF |
| 外部数据源 | tdx-api 本地容器可用 | 未接入 ETF 同步 |

实测 tdx-api `/api/kline-all?code=SZ159742&type=day` 返回 1344 根日K（价格 ×1000），159920 返回 3432 根，均更新至 2026-12-07。

## 三、交付内容

### 1. 配置化映射（单一数据源）

新增 `crates/mystery-server/src/hk_index_etfs.json`，Rust 侧 `include_str!` 编译期加载，Python 同步脚本读同一份文件：

| 指数 | ETF | 代码 | 行情最新 |
|---|---|---|---|
| 恒生科技指数 | 恒生科技ETF | sz.159742 / SZ159742 | 1344 根，0.443（12-07）|
| 恒生指数 | 恒生ETF | sz.159920 / SZ159920 | 3432 根，1.310（12-07）|

> 新增港股指数只改这份 JSON + 跑一次 etf-sync，无需改代码。

### 2. 外部 Python 数据源（保留 Python）

新增 `scripts/sync_hk_index_etf.py`：从 tdx-api 拉日K，价格 /1000 还原，按 `(code,date,period)` 幂等 upsert 进 `stock_kline_data`，并补 `stock_industry_info` 名称记录（供搜索/名称补全/自选使用）。

- 已同步：159742 写入 1344 根、159920 写入 3432 根
- 定时任务：交易日 17:55 自动同步（crontab 已加，crontab 备份于 `/home/ubuntu/stock/data/logs/crontab.bak.W549-*`）

### 3. 后端（Rust）

新增 `native_hk_index.rs`：

- `entries()` 提供启用的映射（供 indices / search / 前端共用）
- `is_tracking_etf()` 统一代码格式识别（sz.159742 / SZ159742 / 159742.SZ / 159742）
- `index_items(sql)` 从 `stock_kline_data` 取 ETF 最新收盘，供 `/api/indices` 输出港股指数条目

改动：

- `/api/indices`：返回 2 个港股指数（`kind=hk_index`、`sec_type=etf`、`etf_name`），排在 8 只 A 股指数之后
- `/api/search/all`：新增 ETF 分支（`kind=etf`、`sec_type=etf`），个股分支跳过已配置 ETF 去重
- `native_watchlist::symbol_kind` 识别 ETF 段为 `etf`（自选股 sec_type 自动标注）

### 4. 前端（Leptos WASM）

- `detect_kind` 识别 ETF 段
- 指数页港股指数显示「恒生科技指数（恒生科技ETF·ETF跟踪）」，点击进详情页用 ETF 代码
- 所有标的联想 tag 增加 `etf → "ETF"`（观测条件可识别并写入 `sec_type=etf`）

## 四、验证

### 编译与单测

- `cargo check` 前后端 EXIT=0
- 单测：server 131 全绿（含新增 `native_hk_index` 2 项）；O3 ARM64 release + wasm trunk 均构建成功

### 端到端（O3 真实数据，无鉴权临时实例）

| 验证项 | 结果 |
|---|---|
| `/api/indices` | 返回 10 项：8 只 A 股 + 恒生科技指数 0.443 + 恒生指数 1.31（均到 12-07）|
| `/api/search/all?q=恒生科技` | 唯一结果 `sz.159742 / kind=etf / sec_type=etf`（去重生效）|
| `analyze-live?symbol=sz.159742` | found=true，名称=恒生科技指数，250 日线 / 三浪字段有数据 |
| 加自选 `sz.159742` | 入库 `159742.SZ`，name=恒生科技指数，sec_type 由 `symbol_kind` 判 ETF |
| 建条件规则（target `159742.SZ\|etf`）| 创建成功（id=14），检测输出「MA5/MA233 未金叉（0.44/0.61）」——K线被正确读取参与计算 |
| 生产 HTTPS | root=200，新 wasm `b3045583…` = 200 / 2.7MB |

> 验证用的临时规则（id=14）已从生产库清理；临时 watchlist 用 `/tmp/w549_watchlist.json`，未污染生产自选。

### 部署注意（重要）

排查中发现历史重启脚本用锚定正则 `pgrep -f "^./target/release/mystery-server$"` 匹配 `/proc/PID/cmdline`（末尾含 null byte）不可靠，曾导致杀错进程、生产端口实际跑旧二进制。本次改用「遍历进程 + 排除 `--sql-gateway` + 按 cmdline 匹配」的可靠方式重启，已确认 18620 由新进程监听、health 200、sql-gateway（690543）未动。后续部署建议沿用此方式。

## 五、使用方式

刷新生产页面：

1. **大盘指数**页底部可见「恒生科技指数（恒生科技ETF·ETF跟踪）」「恒生指数（恒生ETF·ETF跟踪）」，点击名称进详情页看完整技术分析
2. **标的分析 / 观测条件**搜索「恒生科技」或「159742」，结果标 `[ETF]`，选中后写入 `sec_type=etf`
3. 详情页「☆ 加入自选」可将 ETF 加入自选股列表；观测条件标的框可加入条件检测（检测取 `stock_kline_data` 日K）
4. 港股行情每个交易日 17:55 自动更新；手动更新：`python3 scripts/sync_hk_index_etf.py --db <db路径>`

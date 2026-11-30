# W217 缠论交互图（复用原版 czsc plot_html）· 自测与交付

> 2026-11-29 · P0–P3 收官后的对齐增强批 · 补齐 W216 如实标注的最后一处功能降级

## 一、背景与目标

W216 交付文档"迁移边界"里如实标注：**原版 plotly 缠论交互图（日/周/月）未用 Rust 重绘**，Rust 版仅以"结构文本 + 中枢列表"降级展示。这是 P0–P3 全量迁移中唯一真正的功能缺口（其余降级项——数据治理随 CLI 继承、daily-rebuild/valuation-sync 走 cron——原版本无网页封装，属对齐而非欠账）。

本批目标：**在不对 Rust WASM 重算 plotly 的前提下，复用原版同源实现补齐交互图**，达到与原版个股页同源的图形展示。

## 二、实现方案（同源复用，不重复计算）

关键发现：原版 `CzscAdapter.plot_html()`（`/mystery/adapters/czsc_adapter.py`）已能生成**自包含 plotly HTML**（主图=K线+MA+分型/笔/中枢盒 → 失败降级 czsc lightweight），正是最佳复用入口。原版 Web 每天正是这条链路在跑（`_plot_cache` → `plot_figure`）。

| 层 | 实现 |
|---|---|
| 关键约束 | 原版 db 仅 ubuntu 用户可写；Rust server 进程本身即为 ubuntu 用户 → 直接 fork 生产 venv python 即可写库，无需改原版代码、无需提权 |
| 后端 | `main.rs` 新增 `AppState.venv_python`（从 `MYSTERY_CLI_PATH` 同目录推导 python，可用 `MYSTERY_VENV_PYTHON` 覆盖）；新增 `GET /api/stock/chan-image?symbol=&freq=` handler |
| 生成逻辑 | handler 在 `spawn_blocking` 里 fork venv python 内联脚本：`AnalysisService(load_config()).market.fetch_bars(symbol,freq)` → `CzscAdapter().plot_html(series,tail_bars=400)` → stdout 返回 HTML；`HOME=/tmp` 绕开 czsc 缓存目录权限 |
| 安全 | symbol 白名单（字母数字+至多一个点，5~12 字符）、freq 白名单（1d/1w/1M），非法参数 400；`sys.argv` 传参不拼进脚本，杜绝注入 |
| 前端 | `StockFullView` 缠论结构区加"📈 缠论交互图（czsc 原版同源）"按钮，点击展开 `<iframe src="/api/stock/chan-image?symbol=&freq=...">`；切换日/周/月自动重载；可收起 |
| 样式 | `style.css` 加 `.chan-chart-wrap iframe.chan-chart`（桌面 720px / 移动端 520px） |

## 三、自己测试（不靠用户）

| 检查 | 结果 |
|---|---|
| 后端编译 | `cargo build --release -p mystery-server` 通过（仅既有 `pinyin::matches` 未用告警） |
| 单测 | `cargo test -p mystery-server chan_image_tests` → **2/2 PASS**（symbol 白名单含注入/多点/空格用例、freq 白名单） |
| 前端编译 | `trunk build --release --public-url /rust/` 通过（仅既有告警），wasm hash 全新 |
| API 实测 | `/api/stock/chan-image?symbol=600872.SH&freq=1d` → HTTP 200、`text/html`、236KB、耗时 2s；非法 symbol/freq 均 400 |
| 图表结构核验 | HTML 内含 plotly + candlestick(K线) + 11×scatter(均线/笔) + 8×rect(中枢盒) + bar(量) + table，与原版 `_build_chan_figure` 结构一致 |
| 公网 HTTPS | `https://o3.zzhappyxiaowu.dpdns.org/api/stock/chan-image?...` → 200、236555 bytes、content-type text/html |
| Playwright E2E | **24/24 PASS**：API 层 6 项（200/html/plotly/candlestick/体量/非法400）+ 交互图按钮/iframe出现/src正确/图表加载/收起 + P3 原8区回归 + 全侧栏6页回归 + 移动端侧栏收起 + 无JS异常 |
| 服务重启 | 复用完整 env（WEB_DIR/CLI_PATH/DB_PATH/LOG_DIR/SQL/写开关）重启，health 200；env 从旧进程原样复现 |

## 四、迁移边界（如实说明）

- **缠论图由原版 czsc 生成，不在 Rust WASM 重算**：Rust server fork 生产 venv python 调用原版 `CzscAdapter.plot_html()`，图表与原版个股页**完全同源**；plotly.js 走 CDN，需公网可访问。
- **首次生成约 2s**（czsc 结构重建），后续依赖 python 进程自身无缓存（每次请求重算）；如访问频繁可后续加内存缓存（本批未做，避免缓存代际与盘后 K 线不一致）。
- 交互图是对 W216"结构文本降级展示"的**增强补齐**，原结构文本/中枢表保留（互为降级对照），不删除任何既有信息。
- 至此 W216 标注的最后一处功能降级已补齐，P0–P3 全量迁移达成真正全对齐。

## 五、提交状态

| 仓库 | commit | 说明 |
|---|---|---|
| rust_main | 见下 | `venv_python` + chan-image API + 前端交互图 iframe + 样式 + 单测，`[skip ci]` |
| main（czsc_mi） | 见下 | 设计文档登记 W217 + 本交付文档，`[skip ci]` |

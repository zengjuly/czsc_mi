# W239 · CI 全绿 + O3 升级到纯 Rust 全原生 + 缠论图 symbol 格式修复

日期：2026-11-30
分支：main（最新 `bb5778c` W238 → 本轮修复后新提交）
目标机：O3（`o3.zzhappyxiaowu.dpdns.org`，aarch64，132.226.109.15）

## 一、结论（先看这里）

| 项 | 结果 |
|---|---|
| CI 构建（W238 修复验证） | ✅ run `46387940857` **全绿**，13 步骤全 success，trunk 预编译安装数秒完成 |
| O3 代码版本 | 从 `rust_main@7e5b3b7`（W233）升级到 `main@bb5778c`（W236+W237+W238 全原生） |
| O3 编译 | 本地 aarch64 工具链编译 server（11m48s）+ web wasm（增量），全成功 |
| 观测条件手动检测（W237 原生） | ✅ `/api/watch/rule/check` 200，508 条规则原生求值，输出逐条条件判断 |
| 缠论图（W236 原生） | ✅ 修复 symbol 格式 bug 后 200，239KB HTML，Plotly.newPlot 正常 |
| **本轮新发现并修复的 bug** | **缠论图 handler 用内部格式 `000001.SZ` 查库，但 O3 库 code 是 `sz.000001` → 404**；加 `data::db_code_of` 转换修复 |

## 二、CI 全绿验证（W238 修复确认）

W238 把 `cargo install trunk`（源码编译 10+ 分钟）改为 `uses: taiki-e/install-action@trunk`（预编译二进制）。推送后新 run `46387940857` 结果：

| 步骤 | 状态 |
|---|---|
| Test core / Build server | ✅ success |
| **Install trunk (prebuilt)** | ✅ success（从 in_progress 10+min → 数秒） |
| Build web (wasm32) / Package / Upload artifact | ✅ success |

artifact `czsc-mi-rust` 产出（2.9MB，sha256 `6e8924d8...`），但为 **x86_64**（ubuntu-latest），而 O3 是 aarch64，故不直接用 CI artifact——沿用 O3 本地 aarch64 工具链编译。

W239 提交（`ed1dea2`，含缠论图 bug 修复）推送后再次触发 CI run `46398008808` **同样全绿**（13 步骤全 success），确认修复代码在 CI 上也通过。

## 三、O3 部署过程

### 3.1 环境事实（关键）
- O3 架构 **aarch64**，无系统 PATH 中的 cargo，但隐藏完整工具链：
  `/home/ubuntu/.cargo/bin`（cargo/rustc 1.100.1，含 `aarch64-unknown-linux-gnu` + `wasm32-unknown-unknown` target）+ trunk 二进制。
- 内存 11Gi（编译无压力）；crates.io 官方源 0.42s 可达（USTC 镜像反而超时，用默认源）。
- 服务为手动 nohup 启动的孤儿进程（PPID=1），工作目录 `/home/ubuntu/czsc_rust_dev/rust`，无 systemd unit。
- O3 git remote：`git@github.com:zengjuly/czsc_mi.git`；原在 `rust_main@7e5b3b7`。

### 3.2 步骤
1. **备份**：binary → `mystery-server.bak-W233-<ts>`；web dist → `dist.bak-W233-<ts>`。
2. **同步代码**：`git fetch origin main` → `git reset --hard FETCH_HEAD` → HEAD `bb5778c`（W236/W237/W238）。
   确认 `chan.rs`/`watch_eval.rs`/`chan_plot.rs`/`native_watch_check.rs` 全部到位。
3. **编译**（后台，串行）：
   - `cargo build -p mystery-server --release --locked`：11m48s，新 binary 4,862,320 字节（17:43）。
   - `trunk build --release --dist dist`：增量 0.15s，dist 更新（17:43:30）。
   - 仅 dead_code 警告（预期死代码残留），无 error。
4. **重启**：保存原进程 30 项环境变量（`/tmp/w239_orig_env.txt`），kill 旧 PID 332468，用原 env + 新 binary nohup 启动（新 PID 341931）。验证 18620 监听、日志 "listening on http://0.0.0.0:18620"。

## 四、缠论图 symbol 格式 bug（本轮发现并修复）

### 4.1 现象
部署后验证 `/api/stock/chan-image?symbol=000001.SZ&freq=1d` 返回 **404**（而用 `sz.000001` 返回 200/239KB）。

### 4.2 根因
- 前端缠论图 src 取自 `/api/stock/full` 的 `payload.symbol`，格式为**内部标准格式** `000001.SZ`。
- W236 原生 `chan_image_handler` 直接把该 symbol 当数据库 code 查 `stock_kline_data WHERE code=?`。
- 但 O3 生产库 code 全部是 **`sh.`/`sz.`/`bj.` 小写前缀格式**（如 `sz.000001` 平安银行 1100 根K线）。
- → 查库 0 行 → `series.len()<30` → 404。
- **这是 W236 切原生时丢失的 code 格式转换**（原版 Python fork 内部处理了）；本地单测用合成数据未连真实生产库，故未暴露。

### 4.3 修复
`chan_image_handler` 在 `daily_bars` 调用前加：
```rust
// W239 修复：前端 payload.symbol 是内部标准格式 000001.SZ，而数据库 code 是
// sz.000001（小写前缀）。必须经 db_code_of 转换，否则查库 0 行 → 404。
let db_code = data::db_code_of(&sym);
let rs = st.sql.daily_bars(&db_code, 1200).await...
```
与 `stock/detail` handler 已有的 `db_code_of` 口径一致。新增单测 `chan_symbol_to_db_code`：
- `000001.SZ → sz.000001`、`600519.SH → sh.600519`、`920002.BJ → bj.920002`
- 已是库内格式 `sz.000001`/`sh.600519` 原样返回。

### 4.4 部署修复
修复代码已 scp 到 O3，重新编译（增量）+ 重启，验证见第六节。

## 五、验证明细

### 5.1 单测（O3 aarch64 实机）
```
running 1 test
test sector_scan_tests::chan_symbol_to_db_code ... ok
test result: ok. 1 passed; 0 failed; 30 filtered out
```
重编译：`cargo build -p mystery-server --release --locked` 1m45s，exit 0。

### 5.2 本地端点（127.0.0.1:18620）
| 端点 | 结果 |
|---|---|
| `/api/health` | 200，`status=ok engine=rust/axum sql=True` |
| `/api/stock/chan-image?symbol=000001.SZ&freq=1d`（前端实际格式） | **200 / 239119 字节**，`Plotly.newPlot` ×1，含 11 类 trace：K线/MA5/MA10/MA20/分型/笔/中枢/成交量/DIFF/DEA/MACD |
| `/api/stock/chan-image?symbol=600519.SH&freq=1w` | 200 / 145630 字节（周线重采样正常） |
| `/api/watch/rule/check`（POST `{}`） | 200 / 144603 字节，`n_rules=508` 原生求值，逐条输出条件判断（如 MA5/MA233 金叉、MACD(12,26,9)） |
| `/`（根路径） | 200 |

### 5.3 公网端到端（`https://o3.zzhappyxiaowu.dpdns.org`）
| 端点 | 结果 |
|---|---|
| `/api/health` | 200（0.54s） |
| `/` | 200（0.60s） |
| `/api/stock/chan-image?symbol=000001.SZ&freq=1d` | 200 / 239119 字节，`Plotly.newPlot` ×1 |

### 5.4 无头浏览器（公网根路径）
| 检查 | 结果 |
|---|---|
| HTTP / 标题 | 200 / `czsc_mi · Rust Web` |
| WASM 挂载 | ✅ 大盘指数真实数据卡片渲染（上证 3674.49 / 深证 11153.74 等，日期 2026-11-30） |
| 侧边导航 | 13 项全渲染（大盘指数/个股分析/个股完整明细/自选股/全市场扫描/真三振池/板块钻取/板块强度表/系统状态/观测条件/250战法参数/数据维护/定时任务） |
| JS 错误 | **0** |
| 底部分支标识 | `czsc_mi main branch`（分支归一后正确显示 main） |
| 截图 | `/workspace/W239_O3纯Rust升级后首页.png` |

> 结论：O3 已从 W233 旧版升级到 W236+W237+W238 全原生 Rust 版本，缠论图与观测检测两大原生模块在真实生产库上端到端验证通过；公网首页 WASM 正常、零 JS 错误。

## 六、边界与后续

- 仍保留的 Python 桥接点：`scan_market`（板块扫描计算内核，1262 行 + analyze.py 805 行，用户要求"彻底原生"尚未完成）；自选股 3 子命令 `sync-boards`/`import-tdx`/`refresh-board-names`（依赖 tdx_local .blk + fuyao HTTP）。
- O3 的 Python 内部数据层（sql_server.py:18610 / czsc-mi CLI / venv）按 W228 架构澄清必须保留，非"旧版本"。
- 回滚：备份 binary `mystery-server.bak-W233-*` 与 `dist.bak-W233-*` 均在 O3。

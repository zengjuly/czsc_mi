# W537 E-2：编排层 CLI 子命令 Rust 原生化 · 自测交付

## 一、背景与范围

W534 完成批次 E 后，`czsc-native-cli.sh` 包装器对 5 个子命令仍回退 Python：
`scan / watch check / daily / daily-rebuild / valuation-sync`（蓝图中的 E-2 残留）。
本批补齐它们的 Rust `--cli` 编排入口，使包装器白名单可全覆盖，
`MYSTERY_NATIVE_FALLBACK=0` 严格模式下零回退。

边界（W525）：外部数据源服务本体不切 Rust。本批分两组：
- **第一批（本文，已交付）**：scan / watch check / daily —— Rust 核心能力已就绪，纯 Rust 编排。
- **第二批（待办）**：daily-rebuild / valuation-sync —— 依赖外部在线源，Rust 编排层调外部源。

## 二、三处基线核对（动手前）

动手前确认本地沙盒 / O3 / GitHub 三处均为最新最全：

| 位置 | 仓库 | HEAD | tree |
|---|---|---|---|
| 本地沙盒 | `/tmp/czsc_rust` | `d2b84e8` | `5508a160` |
| O3 | `/home/ubuntu/czsc_rust_dev` | `d2b84e8` | `5508a160` |
| GitHub | `zengjuly/czsc_mi` main | `d2b84e8` | `5508a160` |

本地原停在 `b59bd03`（W500）与主线分叉，经 tree 比对确认其与主线 `efdec99`（W500）内容一致
（tree 均 `5aa863f8`，仅 commit message 不同），已 reset 到 `d2b84e8` 对齐。

O3 SSH：域名 `o3.zzhappyxiaowu.dpdns.org`（解析 132.226.109.15），**走默认 22 端口**
（10022 是 O1 的，O3 上不通）。cargo 需 `source ~/.cargo/env`。

## 三、实现要点

### 3.1 native_cli_orch.rs（新增，~240 行）

统一 `--cli scan/watch/daily` 分发：

| 子命令 | 对齐 Python | Rust 核心复用 | 参数覆盖 |
|---|---|---|---|
| scan | `_cmd_scan`/`_cmd_scan_body` | `native_bg_scan::cli_scan` | `--watchlist/--market/--limit/--report/--no-persist` |
| watch check | `watch_cli.py::_cmd_watch` + `watch_service.py::evaluate_all` | `native_watch_check::evaluate_all_filtered` | `--schedule/--period/--no-notify/--symbol` |
| daily | `_cmd_daily` | `build_scan_rows` + `write_report` | `--watchlist/--limit/--min-score/--symbols` |

- scan 高级参数（`--signal/--resume/--as-of/--board/--bg-task-id`）明确报错不静默降级；
  cron 主链路（daily_pipeline.sh 5/5）只用 `--watchlist --report`，已覆盖。
- watch `--schedule` 复刻 `watch_schedule.due_periods()` 纯函数（北京时间 30m/60m/daily/weekly
  触发时刻，周末跳过，非触发时刻返回 `{"skipped":true}` 快速 no-op）。

### 3.2 native_bg_scan::cli_scan（新增）

同步扫描入口（区别于 `bg_scan` 的后台子进程+台账心跳）：构建 rows → 落库 → 可选报告/通知。
`--no-persist` 走 `build_scan_rows` 只读，不写库。

### 3.3 native_watch_check 重构

- 提取 `evaluate_impl(c, notify, symbol_filter, periods)`，复刻 Python 的周期过滤语义：
  `periods` 指定时只评估含这些周期条件的规则；AND 规则需周期齐备、OR 规则一个命中即可。
- `evaluate_all`（Web handler 用）返回结构不变，零回归。
- `evaluate_all_filtered`（CLI 用）返回 Python 同构 `{"rows":[...],"notified":N}`。

### 3.4 🐛 修复既有 bug：watch_eval 取 K 线取最早 400 根

**对拍中发现**（非本批引入，W237 既有）：`closes_for` 用 `ORDER BY date ASC LIMIT 400`
取最早 400 根日K。生产库 600415 有 2000 行且历史价被复权（最早 2.79 / 最新 12.18），
导致 Rust 判定用陈旧价，与 Python `load_kline()`（取全量、用末尾最新值）严重不符——
修复前 **145/783 命中结论不一致**，切 Rust 会大面积误报。

修复：所有周期分支改为子查询 `ORDER BY date DESC LIMIT N` 取最近 N 根，外层升序还原
（watch_eval 用 `closes[len-1]` 判定）。覆盖 daily/weekly/30m/60m/sector_kline。

## 四、对拍验证（O3 真实 DB，隔离 fixture/只读）

| 场景 | Python | Rust | 结果 |
|---|---|---|---|
| watch check --period daily | `czsc-mi watch check` | `--cli watch check` | **rows 783/783，命中结论 0 差异** |
| watch 条件文本 | 同上 | 同上 | 归一化后 783/783 一致（277 处仅 MA 末位 ±0.01 舍入，不影响命中） |
| watch name | 同上 | 同上 | 20 处差异：W511 有意改进（真实股票名 vs 规则名），产品期望，保留 |
| scan --no-persist --limit 5 | `czsc-mi scan --no-persist` | `--cli scan --no-persist` | symbols 集合一致（600872/000100/000157/000400/000404），rows 41 字段 |
| daily --limit 3 | `czsc-mi daily` | `--cli daily` | Excel/HTML 正常生成（报告内容 W535 已验零差异） |
| 单元测试 | — | — | **121 passed**（117→121，新增 4 项周期/路由单测） |

对拍环境：`MYSTERY_DB_PATH=/home/ubuntu/stock/data/db/mystery_cache.db`，`--no-notify`
避免通知打扰；scan/daily 用 `--no-persist`/`MYSTERY_OUTPUT_DIR=/tmp/w537_out` 隔离。

## 五、编译与验证

- 本地 `cargo check -p mystery-server`：通过（30 unused 警告，既有）
- 本地 `cargo test -p mystery-server`：121 passed
- O3（aarch64）`cargo build --release -p mystery-server`：通过（2m33s）

## 六、提交与回滚

本地 2 个 commit（W537 实现 + bars 修复），一次性 push（不 squash、不改历史）。

回滚：
- 实现：main.rs 去掉 `native_cli_orch` 拦截与 `mod` 声明，删 `native_cli_orch.rs`，
  `native_bg_scan`/`native_watch_check` 回退对应改动。
- bars 修复：单独 revert `fix(W537)` commit 即回到陈旧价口径（不推荐，会恢复误报）。
- 包装器未切换前生产仍走 Python，切换见第二批完成后统一操作。

# W532 批次 C · minute-macd（分钟 MACD 监控）Rust 化 · 自测交付

## 一、交付内容

| 项 | 内容 |
|---|---|
| 新增文件 | `crates/mystery-server/src/native_minute_macd.rs`（+900 行，含 10 单测） |
| 修改文件 | `crates/mystery-server/src/main.rs`（注册 `mod native_minute_macd;` + `--cli` 分发） |
| 入口 | `mystery-server --cli minute-macd <sync\|rebuild\|rebuild-60m\|detect\|run\|format-notify> [args...]` |
| 对应 Python | `mystery/services/minute_macd.py`（555 行）+ `core/macd.py` + `adapters/minute_source.py` + `store/_repos/min30_repo.py` |

边界遵守：**tdx-web 8080 分钟数据源保留外部服务**（生产路径用 curl 拉 REST，与 fuyao/duckdb 同属外部源不切）；czsc_mi 本模块内的取数编排、60m 聚合、写库、MACD 状态差分、五档飞书通知全部 Rust 原生化。

## 二、实现要点（Rust ↔ Python 逐口径同构）

1. **MACD(12,26,9)**：EMA 首值用第一根 close 初始化；`DIF=EMA12-EMA26`，`DEA=DIF 的 9 日 EMA`，`柱=(DIF-DEA)*2`；输出 `dif/dea/hist` 按 Python `round(x,4)`（Rust 用格式化串贴近 banker's rounding）。
2. **W184 粘合死区**：`阈值=max(0.01, 0.02*max(|DIF|,|DEA|))`（env `MYSTERY_MACD_DEADZONE_ABS/REL` 可覆盖）；死区内 `state=粘合`、`cross=None`，但 `raw_state` 保留真实方向。
3. **W249 展示/通知分工**：状态表写 `state=raw`（供报告展示真实方向）；通知翻转门闩用 `state`（含粘合），死区内不上报翻转——精确复刻 `detect_crosses` 的双口径。
4. **_drop_unclosed_bar**：从尾部剔除 `dt > now` 的 bar；`--now` 注入固定时刻（对拍用），生产取 `datetime.now()`。
5. **60m 聚合**：`aggregate_60min` 按日分组、天内按 dt 排序、每 2 根合并（首开/最高/最低/末收/量额求和），单次 HTTP 拉 30m 后本地派生（W122 请求减半）。
6. **写库**：`INSERT OR REPLACE` 幂等；`sync` 尾 16 根回写 + 60m 全量覆盖（W150/W232 修正相位残留）；`rebuild` 全量覆盖 + `--limit`；`rebuild-60m` 先删该票 60m 再从当前 30m 聚合重建；`prune` 滚动裁剪（30m 20 天 / 60m 40 天，env 可覆盖）。
7. **五档通知**（W192）：持仓 > P1 > P2 > P3 > P9，档内细分 死叉/60m 金叉/30m 金叉；强势自选（站上 5 周均线）金叉加 🔥；首次基线沿用金叉/死叉两段式。`format_notification` 逐字符对齐。
8. **watchlist 复用**：直接复用 `watchlist::tier_of`（held 恒最高挡）+ `norm_priority`（1/2/3/9 白名单），与 P2-b 实现一致。
9. **飞书通知**：curl 子进程零依赖，走 macd 专用机器人（env `FEISHU_WEBHOOK_MACD` > 配置文件 > 内置默认 URL），前缀 `[CZSC-MI MACD · O3]`（W148 多机标识）。

### 支持 args

| 参数 | 用途 |
|---|---|
| `--bars-json <file>` | 分钟 K fixture `{code:[bar,...]}`（对拍模式，绕开 tdx-web 在线不可复现） |
| `--watchlist-json <file>` | 覆盖 watchlist（含 held/priority），对拍用 |
| `--names-json <file>` | 覆盖股票名称（绕开 `get_stock_name` 查库），对拍用 |
| `--ma5w-json <file>` | 覆盖 5 周均线判定（绕开 MarketDataClient 日K重采样），对拍用 |
| `--now <str>` | 固定 now（`'YYYY-MM-DD HH:MM:SS'`），对拍用 |
| `--symbols a,b,c` | 显式指定代码（否则取 watchlist） |
| `--limit <n>` | rebuild 重拉根数 |
| `--no-first-all` / `--no-notify` / `--no-sync` | 对齐 Python CLI 三个开关 |
| `--events-json <file>` / `--first` | `format-notify` 内部调试：格式化事件为飞书文本 |
| `MYSTERY_MIN30_KEEP_DAYS` / `MYSTERY_MIN60_KEEP_DAYS` | 30m/60m 保留天数（默认 20/40） |
| `MYSTERY_MIN30_WORKERS` | workers 输出字段（对拍值，Rust 串行处理） |

## 三、对拍验证（5 action + 通知文本，零差异）

对拍全程用隔离 DB 副本（`MYSTERY_DB_PATH` 指向 `/home/ubuntu/min30_fixtures/*.db`），**未碰生产库**。

### 3.1 action 主流程（3 只票 × 80 根 30m，覆盖金叉/死叉/粘合）

| 场景 | 方法 | Python | Rust | 结果 |
|---|---|---|---|---|
| `sync` | tail16 回写 30m + 60m 全量覆盖 | 180 行 | 180 行 | ✅ 逐字段一致 |
| `rebuild --limit 60` | 全量覆盖两表 | 279 行 | 279 行 | ✅ 一致 |
| `rebuild-60m` | 删 60m 后从 30m 聚合重建 | 99 行 | 99 行 | ✅ 一致 |
| `detect`（首次基线） | 状态表空 → 首报 | 3 事件 | 3 事件 | ✅ events 逐字段一致 |
| `detect`（第二次） | 状态表非空 → 仅报翻转 | 0 事件 | 0 事件 | ✅ 一致 |
| DB 快照 | kline30 全字段 + macd_state 全字段 | — | — | ✅ 逐行一致 |

Python 侧 monkeypatch `fetch_minute_bars` / `_name_of` / `above_5week_ma` / `send_notification`，与 Rust fixture 注入对齐；对比时剔除 `ts`/`elapsed_s`/`notified`（时间/通知层字段，属可忽略项）。

### 3.2 通知文本（`format_notification` 逐字符对拍）

| 场景 | 内容 | 结果 |
|---|---|---|
| 首次基线 | 金叉/死叉两段式 + 展示计数 | ✅ 逐字符一致（忽略时间行） |
| 非首次五档 | held/P1/P2/P3/P9 + 档内细分 + 🔥强势 + （原状态） | ✅ 逐字符一致 |

### 3.3 单测

96 passed（原 87 + 新增 9：EMA 种子、MACD 状态/金叉、粘合死区、60m 聚合、未收盘剔除、tier、通知五档、round）。

## 四、关键差异记录

1. **双口径状态**：报告展示用 `raw_state`，通知翻转用 `state`（含粘合）。这是 W249 修复「宝新能源 000690 30m 已死叉但报告残留上午金叉快照」的核心，实现时状态表写 `state=raw`，通知门闩读 `state`（粘合抑制）。
2. **60m 全量覆盖**：W232 因 `aggregate_60min` 配对相位取决于 30m 起点奇偶，历史残留旧相位 bar 在 tail 外不会被覆盖 → 多机 60m MACD 不一致。本实现 `sync` 阶段 60m 全量 upsert（非尾 16 根），复刻该修复。
3. **无 pandas 依赖**：Rust 侧不引入任何 HTTP/数据科学库；生产拉数用 curl 子进程，与现有 `native_watch_check` 飞书发送同构，编译产物零新增依赖。

## 五、批次 C 完成度与剩余

批次 C（分钟 MACD）**已完成**：`minute-macd` 5 action + `format-notify` 调试入口全部零差异。
剩余批次：D（mifav-sync / rebuild 8 类 / launch_rebuild 残留）、E（feishu_notify + cron 编排 11 个 shell 全切）、F（删除 Python 实现 + 归档）。

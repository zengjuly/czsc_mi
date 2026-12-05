# W525 czsc_mi 本模块全量 Rust 化 · 切分蓝图

## 一、边界（用户 2026-12-05 拍板）

> **外部数据源服务不切 Rust，只切 czsc_mi 仓库内的 Python 实现。**

| 分类 | 项目 | 处置 | 理由 |
|---|---|---|---|
| 外部数据源服务 | tdx-api 容器（8080，`czsc-mi-tdxapi.service`） | **保留 Python** | 通达信协议容器，独立服务，不在 czsc_mi 仓库内 |
| 外部数据源服务 | Financial-API / market.duckdb / marketdb CLI | **保留 Python** | 独立项目（`/home/ubuntu/stock/Financial-API`），Rust 侧通过 CLI/HTTP 调用 |
| 外部数据源服务 | Fuyao（fuyao.py index-historical） | **保留 Python** | 同花顺取数脚本，属外部数据源 |
| czsc_mi 本模块 | `mystery/` 包、`scripts/` 脚本、cron 编排 shell、CLI 子命令 | **全切 Rust** | 仓库内自维护业务代码；Rust 通过 HTTP/CLI 调外部源并自己写库 |

**一句话**：数据源服务本体不动；czsc_mi 仓库里"调用数据源 → 写库 → 编排"的所有 Python 全部用 Rust 重写，对拍通过后删除。

## 二、入口全景与映射（czsc_mi 仓库内）

### 2.1 已切 Rust（W495–W524，生产 engine=native-rust）
扫描/报告/通知/观测/watchlist/SQL 网关(18610)/个股分析/板块研判/后台任务编排。

### 2.2 待切：Python services（约 1.1 万行）
| 组 | CLI 子命令 / 服务 | 外部依赖 | Rust 目标模块 | 批次 |
|---|---|---|---|---|
| A 纯本地 | `audit`（store/audit.py 只读 SQL） | 无 | `native_maintain.rs` | A |
| A 纯本地 | `cleanup`（services/retention.py） | 无 | `native_maintain.rs` | A |
| A 纯本地 | `sync-turnover`（services/sync_turnover.py） | 无（读股本快照→写 turn） | `native_maintain.rs` | A |
| B 取数写库 | `sync --period daily/weekly/monthly`（sync.py 680 行） | tdx-api(8080 HTTP) | `native_sync.rs` | B |
| B 取数写库 | `sync-shares`（sync_shares.py 288 行） | marketdb/duckdb + Fuyao | `native_sync.rs` | B |
| B 取数写库 | `sector-sync-kline`（sync.py） | Fuyao index-historical | `native_sync.rs` | B |
| B 取数写库 | `sync_major_indexes.py`（force 指数日K） | Fuyao | `native_sync.rs` | B |
| B 取数写库 | `valuation_sync.sh`（估值/股息） | Financial-API | `native_sync.rs` | B |
| B 取数写库 | `rebuild_meta_from_marketdb.py`（名称表） | duckdb（只读） | `native_sync.rs` | B |
| C 分钟MACD | `minute-macd sync/rebuild/rebuild-60m/detect/run`（minute_macd.py 555 行） | 分钟K源 + 飞书 | `native_minute_macd.rs` | C |
| D 外部同步 | `mifav-sync --instance o3`（mifav_sync.py 310 行） | O2 HTTP | `native_mifav.rs` | D |
| D rebuild | `rebuild --target X`（8 类，data_rebuild.py） | 各数据源 CLI | `native_rebuild.rs` | D |
| D 残留调用 | `launch_rebuild`（main.rs:1515 调 `czsc-mi rebuild`） | — | 改调 `native_rebuild` | D |
| E 通知 | `feishu_notify.py`（日报飞书卡片） | 飞书 webhook | `native_notify.rs` | E |

### 2.3 待切：cron 编排 shell（11 个任务）
| shell | 当前调用 | 切换目标 |
|---|---|---|
| `daily_feishu.sh` | daily_pipeline.sh + feishu_notify.py | Rust 入口 + native_notify |
| `daily_pipeline.sh` | sync / sector-sync-kline / sync-shares / sync-turnover / audit / scan / watch / cleanup | 全部 `--cli` |
| `daily_rebuild.sh` | `czsc-mi daily-rebuild` | `--cli daily-rebuild` |
| `weekly_shares.sh` | sync-shares / audit / sync-turnover | `--cli` |
| `valuation_sync.sh` | valuation_sync 服务 | `--cli` |
| `minute_macd_watch.sh` | `czsc-mi minute-macd run` | `--cli minute-macd run` |
| `watch_heartbeat.sh` | `czsc-mi watch check --schedule` | `--cli watch check` |
| `rebuild_60m_close.sh` | `czsc-mi minute-macd rebuild-60m` | `--cli` |
| `sync_major_indexes.py` | sync_major_indexes 服务 | `--cli` |
| `rebuild_meta_from_marketdb.py` | 直读 duckdb | `--cli` |
| `marketdb auto-sync` | **外部数据源，不动** | 保留 |

**cron 切换采用统一入口**：`czsc-mi <cmd>` → `mystery-server --cli <cmd> [args]`。Rust 侧实现 `--cli` 分发层，输出与 Python 同构（JSON 或文本），cron shell 只替换命令前缀。

## 三、统一 CLI 分发层设计

```
mystery-server --cli <subcommand> [args...]
  ├─ audit                 → native_maintain::audit()
  ├─ cleanup               → native_maintain::cleanup()
  ├─ sync-turnover         → native_maintain::sync_turnover()
  ├─ sync                  → native_sync::sync()
  ├─ sync-shares           → native_sync::sync_shares()
  ├─ sector-sync-kline     → native_sync::sector_sync_kline()
  ├─ sync-major-indexes    → native_sync::sync_major_indexes()
  ├─ valuation-sync        → native_sync::valuation_sync()
  ├─ rebuild-meta          → native_sync::rebuild_meta()
  ├─ minute-macd <act>     → native_minute_macd::run(act)
  ├─ mifav-sync            → native_mifav::sync()
  ├─ rebuild --target X    → native_rebuild::run(target)
  └─ daily-rebuild         → native_sync::daily_rebuild()
```

- 环境变量继承 Python CLI 约定（`MYSTERY_DB_PATH` / `MYSTERY_REPORT_DIR` / `THS_FUYAO_SCRIPT` / `THS_MARKETDB_DIR` / `TDX_API_URL` 等）。
- 写库任务沿用 `hold_task_lock`（W49 互斥）：Rust 侧用同一张任务锁表实现。
- 退出码与 Python 对齐（0 成功 / 非 0 失败），cron 判定不误判。

## 四、对拍验证方案（每批必做）

1. **只读类（audit/cleanup dry-run）**：同一 DB，Python 与 Rust 各跑一次，JSON 逐字段 diff 必须零差异。
2. **写库类（sync-turnover/sync-*/rebuild）**：DB 快照备份 → Python 跑 → 导出结果表 checksum；还原 → Rust 跑 → 导出 checksum；两者一致。
3. **临时目录**：对拍用 `MYSTERY_DB_PATH` 指向副本，绝不污染生产库（W513 教训）。
4. **生产灰度**：对拍通过后切 cron，观察 1–2 个交易日 + 飞书通知 + Web 展示。

## 五、批次计划与回滚

| 批次 | 内容 | 回滚点 |
|---|---|---|
| A | 纯本地三件套 + `--cli` 分发层 | 保留原 Python，cron 不动 |
| B | 取数写库类（sync/sync-shares/kline/估值/名称） | 逐子命令对拍，cron 分批切 |
| C | 分钟 MACD | 同上 |
| D | mifav + rebuild 8 类 + launch_rebuild 残留 | 同上 |
| E | 日报通知 + cron 编排全切换 | 全量回归后 |
| F | 删除 czsc_mi Python 实现 + 归档 | git tag 回滚 |

**原则**：每批独立可验证、可回滚；任一批对拍不过不进入下一批；生产库只在灰度通过后由 Rust 写。

## 六、进度跟踪

- [x] 边界确认（用户 2026-12-05）
- [x] 入口全景盘点
- [x] 本蓝图归档
- [x] 批次 A：纯本地三件套（W526 已完成，4 项对拍零差异）
- [x] 批次 B：取数写库类（W527 sync-major-indexes + W528 sector-sync-kline + W529 sync-shares + W530 rebuild-meta + W531 sync-daily 全部完成，对拍零差异）
- [x] 批次 C：分钟 MACD（W532 完成，5 action + DB 快照 + 通知文本逐字符零差异，96 tests）
- [x] 批次 D：mifav + rebuild 8 类 + launch_rebuild（W533 完成，4 场景零差异，104 tests）
- [x] 批次 E：日报通知 + cron 编排（W534 完成，日报全文逐字符一致，112 tests；E-2 残留回退项另计）
- [x] 专项 W535：通达信经典 56 行业口径切换（日报「行业板块」sheet + 前端强度表从同花顺切到 `tdx_880`，56/56 逐字段零差异，117 tests）
- [x] 专项 W536：个股→通达信 56 行业归属映射（injoyai 网络源，5520 行全覆盖，related 逐字段 56/56 零差异，117 tests）
- [ ] 批次 F：删除 czsc_mi Python 实现（E-2 已清零，但删除范围需细分：`mystery/adapters/*.py` 数据源客户端 + daily-rebuild/valuation-sync 编排属外部数据源链路，须保留，不能随 F 一并删除；单独批次执行）
- [x] E-2 残留清零（W537）：16 个本模块编排入口全部 Rust 原生化；严格模式 `MYSTERY_NATIVE_FALLBACK=0` 零意外回退
  - [x] E-2 第一批（W537）：scan / watch check / daily —— 纯 Rust 编排，O3 真实 DB 对拍命中结论 783/783 零差异；顺带修复 `closes_for` 取最早 400 根陈旧价的既有 bug（145/783 误判）
  - [x] E-2 第二批（W537-B）：daily-rebuild / valuation-sync —— 用户决策归为外部数据源（直连 ths/tdx/Financial-API 在线源），保留 Python，包装器显式标注「非回退」、严格模式放行；O3 探针验收 16 Rust + 2 外部源 + 1 未知拦截，0 失败

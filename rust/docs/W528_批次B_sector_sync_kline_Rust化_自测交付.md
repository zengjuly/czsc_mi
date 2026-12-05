# W528 批次 B · sector-sync-kline Rust 化 · 自测交付

## 一、交付内容

| 项 | 内容 |
|---|---|
| 提交 | `6047cf6`（已推送 GitHub `main`） |
| 修改文件 | `crates/mystery-server/src/native_sync.rs`（+226 行） |
| 入口 | `mystery-server --cli sector-sync-kline [args...]` |

复用 W527 建立的 fuyao 取数 + fixture 对拍基础设施，新增板块日K同步（写 `sector_kline` 表）。

## 二、实现要点（Rust ↔ Python 同构）

1. **板块清单**：缺省从 `sector_kline` 表 `SELECT DISTINCT sector_code`；`--sector` 可重复指定。
2. **fuyao 码转换**：`ths_880008` → `880008.TI`（`sector_base` + `sector_fuyao_code`）。
3. **增量 start**：有库底板块从 `MAX(trade_date) - days` 重拉；无库底从 `now - days`；`--full-since` 清空全表重灌。
4. **新鲜度快速通道**：≥`--min-ratio`（默认 0.9）板块已最新（库内最新日 ≥ `--latest`）则只补 stale 板块；`--no-fresh-skip` 关闭。
5. **写库**：精确复刻 `sector_repo.upsert_sector_kline`——
   - `volume` 用 int（NaN→0）、`amount` 用 float（NaN→0.0）、缺列兜底 0
   - `ON CONFLICT(sector_code, trade_date) DO UPDATE`，`source_type='ths'`、`update_time=CURRENT_TIMESTAMP`
   - **无 `drop_unclosed`**：板块路径与个股/指数不同，不过滤当日 bar（关键差异）
6. **输出**：JSON 同构（`sectors/synced/failed/rows/max_date/errors`）。

### 支持 args

| 参数 | 用途 |
|---|---|
| `--fuyao-json <dir>` | fixture 目录（`<code>.TI.json`），对拍模式 |
| `--sector <code>` | 指定板块（可重复；缺省=全部存量板块） |
| `--days <n>` | 增量回看天数（默认 15） |
| `--limit <n>` | 最多同步 N 个板块 |
| `--full-since <date>` | 清空后自该日全量重灌 |
| `--latest <date>` | 新鲜度参照交易日（对拍固定） |
| `--no-fresh-skip` | 关闭新鲜度快速通道 |
| `--min-ratio <f>` | 快速通道阈值（默认 0.9） |

## 三、对拍验证（3 场景零差异）

对拍全程用隔离 DB 副本，未碰生产库。

| 场景 | 方法 | Python | Rust | 结果 |
|---|---|---|---|---|
| 主流程 | 3 板块（2 有库底）fixture，逐行 diff | 18 行 | 18 行 | ✅ 完全一致 |
| 关闭新鲜度 | `--no-fresh-skip` 全量路径 | 18 行 | 18 行 | ✅ 一致 |
| `--sector` 无库底 | 显式指定 881001.TI（无库底） | 8 行 | 8 行 | ✅ 一致 |

Python 侧 monkeypatch `ThsClient._run_fuyao` + `get_latest_trade_date` 注入固定值，与 Rust `--fuyao-json`/`--latest` 对齐。

**单测**：83 passed（原 81 + 新增 2：sector_base/sector_fuyao_code）。

## 四、关键差异记录

`sector_kline` 写库路径与个股/指数 `stock_kline_data` 的关键不同——**无未收盘剔除**：Python `sync_sector_kline._one` 直接 `get_index_daily` → `upsert_sector_kline`，中间不调 `drop_unclosed_daily`。Rust 实现特意去掉该步骤，对拍确认一致。

## 五、剩余批次（批次 B）

已完成 2/6：`sync-major-indexes`（W527）、`sector-sync-kline`（W528）。
剩余 4 个：`sync-shares`（duckdb+Fuyao）、`sync`（680 行，tdx-api HTTP+duckdb 预同步）、`valuation-sync`（Financial-API）、`rebuild-meta`（duckdb 只读→名称表）。

## 六、回滚点

- 代码回滚：`git revert 6047cf6`
- cron 未切换：本轮只加 CLI 入口，未改任何 cron/生产调用，零生产影响。

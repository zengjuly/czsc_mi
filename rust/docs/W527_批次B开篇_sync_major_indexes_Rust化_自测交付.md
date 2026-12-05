# W527 批次 B 开篇 · sync-major-indexes Rust 化 · 自测交付

## 一、边界复述（用户 2026-12-05 拍板）

> 外部数据源服务（tdx-api 容器 / Financial-API·duckdb·marketdb / Fuyao / marketdb auto-sync）**保持 Python**；czsc_mi 仓库内「调用数据源 → 归一 → 写库 → 编排」的 Python 全部切 Rust。

本命令严格遵守：`fuyao.py`（同花顺取数 CLI，外部项目）**不切**；Rust 侧只做「起 fuyao 子进程取数 → 日期/数值归一 → 写 SQLite」。

## 二、交付内容

| 项 | 内容 |
|---|---|
| 提交 | `27914dc`（已推送 GitHub `main`） |
| 新增文件 | `crates/mystery-server/src/native_sync.rs`（409 行） |
| 修改文件 | `crates/mystery-server/src/main.rs`（`--cli` 分发扩展到 native_sync） |
| CLI | `mystery-server --cli sync-major-indexes [args...]` |

### 支持的 args（对拍/生产双模）

| 参数 | 用途 |
|---|---|
| `--fuyao-json <dir>` | fixture 目录（每只指数 `<thscode>.json`），对拍模式，绕开在线不可复现 |
| 缺省 | 生产模式，调 `THS_FUYAO_SCRIPT` 子进程 `index-historical` |
| `--now <date>` | 注入「未收盘当日」，供 `drop_unclosed` 剔除（对拍固定） |
| `--latest <date>` | 注入参照交易日（对拍固定） |
| `--force` | 跳过「已最新」新鲜度判断 |
| `--days <n>` | 回看窗口（默认 15） |
| `--cap <n>` | `_prune_daily` 滚动剪除上限（默认 2000） |

## 三、实现要点（Rust ↔ Python 同构）

1. **8 只宽基指数**：上证/深证成指/创业板指/沪深300/上证50/中证500/科创50/中证1000，顺序与 `index_analysis.MAJOR_INDEXES` 一致。
2. **取数**：`get_index_daily` 等价——fuyao `index-historical` 返回 JSON 数组（`date_ms/open_price/high_price/low_price/close_price/volume/turnover`）；`date_ms` 按 UTC+8 转北京时间日期。
3. **未收盘剔除**：`drop_unclosed_daily` 等价——剔除当日未收盘 bar（W185-A）。
4. **写库**：`kline_repo.upsert_kline` 精确复刻——
   - `_f`：None/NaN → NULL；`_t`：0/负/≥80 → NULL（换手保旧值）；`_d`：日期截断 10 字符
   - `ON CONFLICT ... DO UPDATE`，turn/pctChg 用 `COALESCE(excluded, old)` 保旧值
   - `_invalidate_analysis`：删 `analysis_cache`/`chan_cache`（表缺失静默跳过）
   - `_prune_daily`：超 cap 删最旧行
5. **新鲜度**：`db_min >= latest` 且非 force → 跳过，返回 `skipped=8`。
6. **输出**：JSON 同构（`indexes/synced/empty/failed/skipped/latest/db_min/note`）。

## 四、对拍验证（3 场景零差异）

对拍全程用 `MYSTERY_DB_PATH` 指向隔离副本，未碰生产库（W513 教训）。

| 场景 | 方法 | Python | Rust | 结果 |
|---|---|---|---|---|
| 主流程写库 | 8 指数 × 20 根 fixture K 线，逐行 diff DB | 160 行 | 160 行 | ✅ 完全一致 |
| 新鲜度跳过 | 预置 db_min=11-05 > latest=11-01 | skipped=8 | skipped=8 | ✅ 一致 |
| COALESCE 保旧值 | 预置 turn=5.5/pctChg=9.9，fixture 同日 turn=None | (5.5, 9.9) | (5.5, 9.9) | ✅ 一致 |

对拍 fixture：8 份固定 JSON（`date_ms` 北京时间零点 epoch），刻意含一根「当日未收盘」bar 验证剔除逻辑。Python 侧 monkeypatch `ThsClient._run_fuyao` + `unclosed_daily_date` 注入固定值，与 Rust `--fuyao-json`/`--now` 对齐。

**单测**：81 passed（原 76 + 新增 5：db_code_of/to_ths_code/norm_t/date_ms_to_cn/parse_fuyao）。单测曾抓到 `to_ths_code` 丢点号 bug（`000001.SH`→`000001SH`），已修正。

## 五、剩余批次（批次 B 未完成部分）

本命令是批次 B 的开篇，验证了「Rust 调外部源子进程 + 归一 + 写库 + fixture 对拍」模式可复制。批次 B 剩余：

- `sync-shares`（marketdb/duckdb + Fuyao）
- `sector-sync-kline`（Fuyao index-historical，与本次同通道，可直接复用 `native_sync` 的取数+写库）
- `sync`（680 行，tdx-api HTTP + duckdb 预同步，最复杂）
- `valuation-sync`（Financial-API）
- `rebuild-meta`（duckdb 只读 → 名称表）

后续命令复用 `native_sync.rs` 已建立的 `parse_fuyao`/`upsert_bars`/`drop_unclosed` 基础设施。

## 六、回滚点

- 代码回滚：`git revert 27914dc`
- cron 未切换：本轮只加 CLI 入口，未改任何 cron/生产调用，零生产影响。

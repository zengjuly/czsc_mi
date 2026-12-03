# W501 wave3/wave3_portfolio 组合引擎按扫描池重算原生化

> 交付时间：2026-12-04　依赖：W498（stocks/top10 原生化）、W499（bg 原生化）、W245（wave3 纯函数对拍）
> 目标：去除板块扫描结果里 `wave3_portfolio` 复用全市场快照口径（pool_size=5585）的残留差异，
> 按当前扫描池逐票重算三浪组合风险与仓位缩放，与生产 Python 逐字段一致。

## 一、背景与根因

W499 对拍结论：Rust bg/top10 扫描直接取全市场 `scan_type='market'` 完整快照，
其中 `wave3`/`wave3_portfolio` 是全市场扫描（job18，5585 只）算出的组合摘要：

| 字段 | 全市场快照（旧） | 当前板块池（17 只，正确） |
|---|---|---|
| pool_size | 5585 | 17 |
| scanned / loaded | 5550 / 5550 | 17 / 17 |
| portfolio_risk | 84635.01 | 0.0 |
| scale_down | 0.7089 | 1.0 |

Python 的 `attach_wave3_to_results` 每次按当前扫描池重算：全量日 K → resample 周/月 →
逐票 `evaluate` → 候选收收益序列 → `evaluate_portfolio` → summary + compact 回填。
Rust 侧已有 `mystery_core::wave3::evaluate_portfolio` 纯函数（W245 对拍通过），
但**缺「从裸日 K 出发」的编排层**，导致只能复用快照旧值。这是 W499/W500 确认的唯一残留差异。

## 二、实现

### 1. `mystery-core::wave3`（W501 新增 5 个函数）

| 函数 | 作用 | 对齐口径 |
|---|---|---|
| `resample_bars(daily, weekly)` | 日 K → 周/月 K（W-FRI/ME） | Python `market.resample`（_RULE/_MIN_BARS/_AGG），剔除周末、high=max/low=min/open=first/close=last/volume=sum、counts<min 丢弃但保留末组 |
| `daily_returns(daily)` | 日收益序列（按日期对齐） | Python `wave3_scan._returns`：out[dt]=c/prev_c−1 |
| `compact(a)` | assessment → 17 字段精简 | Python `wave3_scan._wave3_compact` |
| `portfolio_summary(result, extra)` | 组合结果 → 15 字段摘要 + 编排元数据 | Python `wave3_scan._wave3_portfolio_summary` |
| `evaluate_portfolio_from_rows(rows, eq, rp, strict, meta)` | 编排入口：裸日 K → 逐票 evaluate → 候选 returns → 组合 → summary + compacts | Python `attach_wave3_to_results` W88 流式路径 |

关键设计：
- **两次 evaluate_portfolio**：首次空 returns 识别候选（候选判定只看 verdict，与 returns 无关），
  再按候选收集日收益序列，二次重算相关性/风险/缩放。对齐 Python「先逐票 evaluate、只对候选收 returns、再一次组合」的语义。
- `compact`/`portfolio_summary` 逐字段复刻 Python，含 `hard="7/7"` 字符串格式、
  `high_corr_pairs` 取数组长度、`disclaimer` 常量等细节。

### 2. `mystery-server::native_scan`（W501 新增 3 个函数）

- `wave3_config()`：读 `MYSTERY_SCAN_WAVE3`（默认开）/`MYSTERY_WAVE3_EQUITY`（1e6）/
  `MYSTERY_WAVE3_RISK_PCT`（0.01）/`MYSTERY_SCAN_WAVE3_STRICT`（默认关），对齐 Python env 默认。
- `wave3_full_daily(sql, symbol)`：读**全量**日 K（不限根数，对齐 Python `_daily_from_db`）。
- `recompute_wave3_portfolio(sql, &mut rows)`：逐只读全量日 K（<60 根跳过，对齐 MIN_BARS=60）
  → 组装 w3rows → 调 core 编排 → 把每只 `wave3`（compact）+ 共享 `wave3_portfolio`（summary）原地回填。
  失败保留快照原值（附加策略硬隔离，不影响既有扫描）。

接线：`scan_top10_native`（top10 池，10 只）与 `bg_sector_scan`（板块全量池，17 只）落库前各调用一次。
market/watchlist 快照路径本身即全市场口径（pool_size=5585），无需重算。

## 三、金标与对拍

金标由生产 venv（`/home/ubuntu/stock/venv`）跑 Python 真实函数导出，两份：

| 金标 | 池 | candidates | portfolio_risk | scale_down |
|---|---|---|---|---|
| `w501_wave3_sector_gold.json` | 881167 非金属材料 17 只 | 0 | 0.0 | 1.0 |
| `w501_wave3_candidates_gold.json` | 16 只真实候选池 | 15 | 84635.01 | 0.7089 |

- `crates/mystery-core/tests/w501_wave3_portfolio_gold.rs`：3 测试
  - sector 池：summary + compacts 逐字段 diff=0
  - candidates 池：summary + compacts 逐字段 diff=0（验证多候选缩放路径）
  - compact 字段形状：17 字段齐全
- 数值容差 1e-7 相对，字符串/布尔精确，对象逐键比对。

## 四、自测结果

- `cargo check --workspace --locked`：通过（仅历史 warning，无新增错误）。
- `cargo test -p mystery-core --test w501_wave3_portfolio_gold --locked`：**3/3 通过**。
- `cargo test -p mystery-core --test wave3_gold --locked`：**5/5 通过**（无回归）。
- `cargo test -p mystery-server --locked native_scan`：**2/2 通过**。
- `cargo build --release -p mystery-server --locked`：通过（aarch64）。

## 五、O3 生产验证（2026-12-04 实机）

1. 编译 release 并用原 MYSTERY_* 环境重启服务，`/api/health` 200。
2. 直接跑 `mystery-server --bg-sector 881167 非金属材料 43aee681 --bg-task-id 43aee681`
   → `{"ok":true,"status":"done","n":17,"job_id":28}`。
3. 落库比对：
   - 旧 job27（W499，未重算）：pool_size=5585 / portfolio_risk=84635.01 / scale_down=0.7089；
   - 新 job28（W501，按池重算）：**pool_size=17 / scanned=17 / candidates=0 /
     portfolio_risk=0.0 / scale_down=1.0 / requested=17 / loaded=17 / failed=0**。
4. `wave3` compact（000833.SZ）：与 Python 金标逐字段 `diff keys: []`。

结论：板块扫描组合字段从全市场口径纠正为当前池口径，与 Python 生产逐字段一致。

## 六、边界

- `MYSTERY_SCAN_WAVE3=0` 时跳过重算，保留快照值（与原版开关语义一致）。
- 无日 K / 日 K < 60 根的标的跳过重算，保留快照值（对齐 Python 单票失败不中断整轮）。
- bg/top10 两条板块扫描路径已接线；market/watchlist 快照本身即全市场口径，不改。
- 两次 evaluate_portfolio 的开销对板块池（10~255 只）可忽略；超大池由上游 W75 自动限流约束。

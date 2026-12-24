# W598B stock_industry_info 行业口径清理 交付说明

> 日期：2026-12-24 ｜ 仓库：`czsc_rust_dev` ｜ 前置：W598 修复 `3a31840`（MYSTERY_SQL_ENABLED 门卫）

## 背景

W598 修复发现：`live_payload_for_analyze` 行业兜底读 `stock_industry_info.industry`，该列整体是**同花顺概念口径**（一带一路/含可转债/5G概念…），另有 88 行表头残留「通达信88」（已随 `3a31840` 清理）。当 spi 表（`stock_primary_industry`）未命中时，兜底就会把概念名当行业名展示。本轮把该列口径整体收敛为**通达信一级行业**。

## 事实链

1. **写入方已不存在**：Rust `native_sync.rs`、`sync_watch_index_daily.py`、`sync_hk_index_etf.py` 均只写 `code_name`，industry 列的概念值是 12-12 同花顺清理前的历史残留，无人维护、必然漂移。
2. **读取方仅 2 处**用 industry 列：`data.rs::stock_industry`（详情 API）与 `native_scan.rs` 行业兜底；其余引用只用 `code_name`/`code`（名称与 universe）。
3. **正确源**：`stock_primary_industry`（source=`tdx_classic_56`，由 `tdx_industry_member` injoyai_tdx 每日 17:50 派生）覆盖 5526/5592（98.8%）；未覆盖 66 只是 member 表源覆盖缺口（如机场/高速类，600004 白云机场不在 56 行业成分内），无法回填。

## 执行内容（纯数据修复，无代码改动）

| 步骤 | 操作 | 结果 |
|---|---|---|
| 备份 | industry 列全量导出 CSV | `data/backups/stock_industry_info_w598_industry_20261224/industry_before.csv`（5592 行） |
| 清空 | `UPDATE stock_industry_info SET industry=NULL` | 5592 行 |
| 回填 | 按 spi 优先级 `tdx_classic_56` 回填 `sector_name` | 5526 行 |
| 验证 | 概念残留 0；600150→船舶、600000→银行、600004→NULL（如实留空） | 通过 |

## 验证

- 现算路径（`--analyze-live-native`）：600150.SH → 船舶/tdx_880431/趋势分 10.39；600000.SH → 银行/tdx_880471/12.51（此前显示"含可转债"）；600004.SH → 空名称（前端显示 `-`）
- 自选 149 只条目：144 只个股行业全覆盖；5 只"未覆盖"为指数/板块（999999/399967/880xxx），走 W576 `sector_kline.sector_name` 板块名兜底，本不该有行业

## 口径约定（防回归）

- `stock_industry_info.industry` = **通达信一级行业名**（唯一维护源：`stock_primary_industry` 派生链）
- 任何新代码不得向该列写入概念/题材口径；行业归属一律以 `native_industry::resolve()`（spi 表）为准，industry 列仅作兜底
- 未覆盖票如实显示空（`-`），不再用概念名填充
- 后续如需补 66 只覆盖缺口，需扩 `tdx_industry_member` 源（injoyai_tdx 成分覆盖不全），另行专项

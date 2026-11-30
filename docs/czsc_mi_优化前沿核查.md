# czsc_mi 优化前沿核查（P2-5，2026-11-04）

> 配套提交（本地 `82442c9` 之后继续，未推送）：`_helpers._invalidate_analysis` 微优化 + `tests/test_invalidate_analysis.py` + 本核查。

## 本轮微优化：缓存失效路径去重归一

`mystery/store/_repos/_helpers.py` 的 `_invalidate_analysis(conn, codes)` 原先对 `codes` 做**两次** `_dot` 归一（两条 `DELETE` 各自 `[( _dot(c), ) for c in codes]`）。改为归一一次、两条 `DELETE` 复用同一参数列表：

```python
params = [(_dot(c),) for c in codes]
conn.executemany("DELETE FROM analysis_cache WHERE symbol=?", params)
conn.executemany("DELETE FROM chan_cache WHERE symbol=?", params)
```

- 行为不变（删除的 symbol 集合完全一致，已用单测锁定）。
- 收益：多票批量写入（`upsert_kline_many`）热路径上省掉近一半的 `_dot`/列表推导 Python 开销；`_dot` 内含 `normalize_symbol` 调用，N 越大越明显。
- 验证：`tests/test_invalidate_analysis.py` 3 项全绿；全量 `pytest tests/` 353 passed / 0 failed。

## 全层优化核查结论：数据层已成熟，安全高收益点基本摘完

对写路径、读路径、缓存、索引、Web、安全面做了并行侦察，结论如下：

| 维度 | 现状 | 说明 |
|---|---|---|
| **索引** | ✅ 完善 | `stock_kline_data` 有 `PRIMARY KEY(code,date,period)` + `idx_kline_fast_query(code,period,date)`；`sector_kline` / `stock_financial_data` 均有索引。`load_kline` 的 `WHERE code=? AND period=? ORDER BY date` 被完全覆盖，读路径非瓶颈。 |
| **写入向量化** | ✅ 已完成 | P2-1（`czsc_adapter`）+ P2-4（`_repos` 层 `upsert_kline`/`upsert_kline_many`/`upsert_sector_kline` 改 `.values+zip` + `executemany`），单票 7.0x / 多票 5.6x。 |
| **分析缓存** | ✅ 生效 | `analyze_one_stock` 走带 **K线指纹键** 的 `AnalysisCache`，`_invalidate_analysis` 在同事务内失效。重复分析同一票命中缓存，无重复全量重算。 |
| **Web 缓存** | ✅ 覆盖 | plot/lightweight 用 `@st.cache_data`；扫描 Excel 结果存 `session_state` 避免 rerun 重算；`_enrich_scan_rows` 仅 Excel 下载按钮触发（非热路径）。 |
| **安全面** | ✅ 干净 | 0 处 `eval/exec`、`0` 处 `shell=True`、0 处裸 `except:`、0 处 f-string 拼 SQL（命中均为 `execute(sql, params)` 参数化）。 |
| **测试覆盖** | ✅ 353 项 | 含本轮新增的写入回归与失效单测。 |

## 剩余可选项（均为边际 / 需谨慎，未自动应用）

| 项 | 性质 | 风险/收益 | 建议 |
|---|---|---|---|
| `schema.sql` 第 50 行 `mystery_analysis_cache` 为**孤儿死表** | 真实 `analysis_cache` 由迁移 `002_analysis_cache.sql` 创建，全仓 `.py` 零引用该名 | 低收益、改 schema 需谨慎（现有库无影响，仅新建库少建一张无用表） | 低优先级，建议单独评审后清理 |
| 单票 `upsert_kline` 每次单票提交 + 2 DELETE | 单票写入模型固有行为 | 批量场景应走 `upsert_kline_many`（已批量），改单票路径收益有限且动事务模型 | 不改 |
| `to_cn_columns` 每次 `df.copy()` | CN 列场景可免拷贝 | 微收益，且拷贝是防御性（避免污染调用方 DataFrame） | 不改 |
| 死代码清理（~2 万行包内可能有无用函数） | 维护性 | 需全量确认非公开 API / 动态调用，误删风险 | 单独审计，不在本轮 |

## 结论

当前代码库在安全、索引、向量化写入、DB 级指纹缓存、Web 缓存、测试覆盖上均已到位。**继续"优化"的明确高收益安全点已经很少**；后续若要推进，建议方向是：① 专项审计死代码并清理；② 补更多行为回归测试；③ 或转向功能/数据质量层面的改进，而非性能微观优化。

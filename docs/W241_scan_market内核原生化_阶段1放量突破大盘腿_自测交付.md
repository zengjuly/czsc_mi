# W241 · scan_market 计算内核原生化 —— 阶段1：W100 放量突破大盘腿 + 金标基线

日期：2026-11-30
分支：main（当前 HEAD `de54dc0`）
关联：W233（7 桥接原生化，唯一保留 scan_market 计算内核）、W240（自选股 3 子命令原生化）
性质：**全量迁移的唯一剩余计算内核**——分阶段推进，本轮完成阶段1。

## 一、结论（先看这里）

| 项 | 结果 |
|---|---|
| 阶段1 目标 | 修复 Rust 评分链与生产口径的真实缺口（W100 放量突破大盘腿），建立逐字段对拍基线 |
| 核心发现 | Rust `scoring::analyze_market_trend` 只实现旧 MA 口径；生产默认 `market_mode=volume_break`（W100），Rust 侧缺失 → 完整路径 score 偏低 |
| 已修复 | 新增 `analyze_market_trend_volume_break` + `evaluate_with_options`（口径选项：market_mode/放量倍数/真三振阈值/高位风控/指数成交量），**原 `evaluate` 保持不变，W197 零回归** |
| 对拍结果 | 完整路径 600312.SH score **46→61 精确复现**（res=75、trend=向上）；3 只股 score 全对齐；W197 金标测试 1/1 仍绿 |
| 已知边界 | 年线否决路径 300436.SZ 共振评分差 5（Rust 33 vs 金标 28，资金腿低量比边界），但 score 恒 0、不影响最终评分与展示 |
| 金标基线 | O3 真实导出：3 股 × 2000 根日K + 带量指数 + 财务 + 完整 payload，落 `/workspace/w241_gold_*.json` |

## 二、为什么这块和前 6 块本质不同

| 维度 | 前 6 块（已原生化） | scan_market（本任务） |
|---|---|---|
| 性质 | 数据读写桥接（CRUD/文件解析/xlsx 读取） | 业务计算内核（信号判定+评分+三浪+缠论+资金流） |
| 对齐方式 | 逐字段/逐字节可对齐 | 需全量移植规则体系并历史 job 对拍 |
| 代码量 | 单模块 100~560 行 | scan.py 1262 + analyze.py 805 + core 规则 ~6000 行 |
| 产物 | 结构化数据 | 完整 AnalysisResult payload（40+ 字段） |

Rust 侧现状：`scan_table.rs` 只**消费** Python 写入的 `scan_results.payload_json` 并派生 66 列；`analysis.rs::analyze_daily` 只输出看板简化 JSON。**没有代码能生成扫描所需 payload**——这是需分阶段补齐的总目标。

## 三、阶段1 详情（本轮实做）

### 3.1 根因定位过程（三次验证逐步收敛）

1. **可行性验证**：用 O3 金标喂 Rust `indicators+scoring`——否决路径 2 股精确复现 score=0；完整路径 600312 差 15 分（Rust 46 vs 金标 61）。
2. **排除数据源假设**：导出带 volume 的 `sh.000001`（731 根，末值 3674.49），Python 现跑 `fetch_index` 也判 MA 口径震荡——数据源与 Python 完全一致。排除"数据源不一致"。
3. **锁定真实口径差异**：金标共振详情含 `放量突破{上涨:true,量倍增:true,突破量MA5:true,量比1.25}`，`共振口径.market_mode=volume_break`、`放量倍增倍数=1.2`、`真三振阈值=80`、`高位风控=off`。而 Rust 实现的是旧 MA 口径、硬编码 85/hard。

### 3.2 修复内容（`mystery-core/src/scoring.rs`）

- `analyze_market_trend_volume_break(index_close, index_volume, ratio)`：三条件（收盘涨 + 量≥前5均量×ratio + 量>前5均量）齐备→向上；MA20/MA60 状态与近120日位置沿用 W71 口径。
- `ScoreOptions { market_mode, volume_boost_ratio, true_threshold, high_position_gate, index_volume }` + `evaluate_with_options(inputs, opts)`。
- `evaluate(inputs)` 原样保留（等价 `evaluate_with_options(default)`），确保 W197 金标零回归。

### 3.3 对拍结果（`tests/w241_volume_break.rs`）

```
600312.SH: rust score=61 res=75 trend=向上 basic=true mw=true | gold score=61 res=75 (diff=0)
300436.SZ: rust score=0  res=33 trend=向上 basic=false mw=false | gold score=0  res=28 (diff=5,否决路径已知边界)
920839.BJ: rust score=0  res=42 trend=向上 basic=false mw=false | gold score=0  res=42 (diff=0)
test w241_volume_break_matches_gold ... ok
test score_chain_matches_python_gold ... ok   # W197 零回归
```

## 四、本轮产物

- 代码：`mystery-core/src/scoring.rs`（+~110 行，volume_break 口径 + options 入口）、`tests/w241_volume_break.rs`（新对拍测试）。
- 金标：`/workspace/w241_gold_payloads.json`、`w241_gold_bars.json`（3 股 × 2000 根）、`w241_gold_index_vol.json`（带量指数）、`w241_gold_fin.json`、`w241_gold_index.json`。
- 本文 + 设计文档第十三章 W241 登记。

## 四点五、CI 与 O3 部署验证（提交后）

| 项 | 结果 |
|---|---|
| 提交 | `43f303a`（main，未 skip ci）；经 O3 deploy key 推送 `de54dc0..43f303a` |
| CI | run `46429639633` 全绿（`build-and-test` → success，main@43f303a） |
| O3 aarch64 编译 | `cargo build -p mystery-server --release --locked` EXIT=0（8m04s）；W241 对拍测试在 O3 真实工具链下同样通过（600312 score=61） |
| 部署 | 备份旧 binary（`.bak-W240-*`）→ `git reset --hard` 到 43f303a → 原 30 项 env 重启（PID 347452→353000） |
| 验证 | 本地 health 200（sql_enabled=true/write_enabled=true）、日志 "listening on 0.0.0.0:18620"；公网 health 200 + 根路径 200 |

> 注：本轮改动仅在 `mystery-core::scoring` 新增函数与测试，尚未被任何 server handler 调用，故部署不改变现有运行时行为——部署验证目的是确认 aarch64 编译/部署链路完整、服务健康。

## 五、后续阶段（全量内核路线，按已拍板"彻底原生"执行）

| 阶段 | 内容 | 状态 |
|---|---|---|
| 1 | W100 放量突破大盘腿 + 金标基线 | ✅ 本轮完成 |
| 2 | 评分链其余口径对齐（资金腿低量比边界、三浪/250 门闩参数化） | 待续 |
| 3 | 未移植规则移植（wave3 41KB / yearline 34KB / mystery_rules 55KB / candlestick 27KB） | 待续 |
| 4 | 40+ 字段 payload 编排（`analyze_one_stock` Rust 等价物） | 待续 |
| 5 | scan 编排（股票池/并发/写库/进度/断点续跑/财务预取/流式） | 待续 |
| 6 | sector_scan 的 stocks/top10/bg 去 fork + O3 部署验证 | 待续 |

> 周期最长的 3/4/5 为"数千行级迁移"。每阶段以本轮金标为对拍基准，逐块验证口径，最终接 6 完成"彻底原生"。

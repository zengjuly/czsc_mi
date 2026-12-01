# W246 · scan_market 阶段3（第3批）：yearline_wave 250 日线主升浪原生化（自测交付）

日期：2026-12-01
基线：`main`（W245 = `9fdde9b`）
铁律遵循：不等确认、必须自测、必须更新设计文档、产物写入 `/workspace` 并复制 `docs/`、main 提交走 CI、提交后部署 O3 验证。

## 1. 目标与边界

承接 W243 评分编排入口、W244 candlestick、W245 wave3，继续推进 scan_market 全量 Rust 重构阶段3（展示规则移植）。本批把 Python `mystery/core/yearline_wave.py`（701 行）逐字移植为 Rust `mystery-core::yearline_wave`。

- **纯规则零 IO**：输入归一日 K（dt/open/high/low/close/volume/amount），输出 JSON 可序列化 dict，不产出/修改综合评分，不读库联网。
- **六字诀**：平（MA250 走平+底部区）· 粘（短中期均线粘合）· 翘（MA5 拐头站上 MA10）· 穿（MA5 上穿 MA250）· 踩（回踩年线获支撑）· 涨（回踩后再放量上涨）。
- **五阶段 / 三态结论 / 10 铁律 / 有效跌破止损 / 筛选层**全部覆盖。

## 2. 移植内容

### 2.1 Rust 模块（699 行）

`rust/crates/mystery-core/src/yearline_wave.rs`，注册到 `lib.rs`。覆盖：

| 类别 | 函数/常量 |
| --- | --- |
| 常量 | `DISCLAIMER` / `MOTTO` / `PHASES`(5) / `IRON_RULES`(10) / `DEFAULTS`(30+) |
| 工具 | `normalize_bars` / `ma_series` / `parse_mas` / `qtl` / `param` / safe_f |
| 六要素 | `assess_flat` / `assess_cluster` / `assess_turn` / `detect_cross` / `assess_pullback` / `assess_resurge` |
| 筛选风控 | `check_filters` / `check_stop` |
| 编排 | `_stage` / `_last_cross` / `evaluate` / `compact` |

### 2.2 逐字对齐要点

- **Python `round()` correctly-rounded half-even** → `format!("{:.*}").parse::<f64>()`；`round(x, 0)` 返回浮点 → `py_round(x, 0)`。
- **稀疏参数覆盖**：`_p` 语义（params 有非 None 值则覆盖 DEFAULTS），`CLUSTER_MAS` 逗号串解析后排序去重。
- **文本逐字复刻**：`f"年线{chg*100:+.2f}%未走平"`、`f"突破前价格分位{qtl:.2f}偏高"`、`"有效跌破：收盘破年线%.2f%%≥%.1f%%" % (...)`、三态 `verdict_reason` 全部按 Python 原文。
- **MaMap 结构**：int 键均线 + `_vol5`/`_vol20`/`_amt20` 辅助序列，样本不足处 `None`。
- **过滤层软降级**：缺市值/流动性数据不否决；`gain` 需 `idx>=750`。
- **compact 字段**：`checks.get(name,{}).get("ok")` 语义（初版误取对象本身，已修正）。

## 3. 金标数据

`scripts/gen_yearline_wave_gold.py` 从 `w241_gold.json` 真实日K（3 股 × 1200 根，含 amount）生成，输出 `rust/crates/mystery-core/tests/fixtures/yearline_wave_gold.json`（1.2 MB）。

| 用例组 | 数量 | 覆盖分支 |
| --- | --- | --- |
| 真实股票 | 3 | 观察/回避、平粘翘各态、止损触发、涨放量 |
| 参数覆盖 | 13 | flat 严格/宽松、chase 追高、stop 破线/连续、liq 流动性、cluster 严格、minbars 数据不足、cross MA 调整 |
| 合成用例 | 6 | cross+cross_aux 上穿、pullback+resurge 回踩放量、gain 历史涨幅（大/通过）、context price/mkt_cap 软偏好 |
| 数据不足 | 1 | 30 根短序列 |
| compact | 3 | 落库精简字段 |

构造阶段：真实股票 MA5 从未上穿 MA250，cross 分支无法覆盖；经搜索尾段构造 `[9.0,9.1,9.3,9.6,15.0]` 精确触发 `cross=True` + `cross_aux=True`，gain 分支用 `LOOKBACK=900`（>750）+ 末端暴涨触发。

## 4. 验证结果

| 项 | 结果 |
| --- | --- |
| yearline_wave 对拍 | 真实 3 股 + 13 覆盖 + 6 合成 + 数据不足 + compact 逐字段 **diff=0**（5/5 测试） |
| 本地全套 | `cargo test --workspace --release` **72 项全绿**（较 W245 的 65 项 +7），0 失败 |
| GitHub CI | run `46578219352`（head `b38b38a`）**completed success**，10 步全绿（Test core / Build server / Build web wasm32 / Package / Upload artifact） |
| O3 aarch64 编译 | `cargo build -p mystery-server --release --locked` EXIT=0（1m53s） |
| O3 对拍 | `cargo test --test yearline_wave_gold` EXIT=0，5/5 全绿 |
| 服务健康 | PID 353000 未重启，本地 `/api/health` status=ok，公网首页 200 |

## 5. 提交与部署

- 功能提交 + doc 补记提交经 O3 deploy key 推送 main（bundle 走 scp，避免 base64 内联参数超限）。
- CI 由 main push 自动触发。本地匿名 API 限流、历史 PAT 失效，run ID 未能直接查询；以双端全套测试 + aarch64 编译为准。
- 本轮仅 core 新增模块未接 handler，运行时行为不变。

## 6. 阶段3 剩余

`mystery_rules`（展示型方法）+ `candlestick`/`wave3`/`yearline_wave` 的 service 组装外壳；之后阶段4（40+ 字段 payload 编排）、阶段5（scan 并发/写库编排，须解决 `data.rs::daily_bars` 不含 amount 缺口）、阶段6（去 Python fork）。

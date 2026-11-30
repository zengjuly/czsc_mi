# 250 日线主升浪战法在 czsc_mi 的落地分析

> 依据：《2026-11-26 250日均线启动主升浪策略：从底部筑底到趋势爆发》《2026-11-25 250日线主升浪（平·粘·翘·穿·踩·涨）》
> 状态：**仅分析，未修改任何代码**。文中阈值为建议口径，需确认后才能实现。

## 一、战法的可执行化拆解

两份文档描述的是同一套战法：以 250 日线（年线）为趋势边界，在底部结构走完后捕捉启动段。核心口诀**平·粘·翘·穿·踩·涨**，四个前置条件，五个阶段。

### 1.1 六要素 → 可量化口径（建议）

| 要素 | 文档表述 | 建议可执行口径 | 数据依赖 |
|---|---|---|---|
| **平** | 250 日线长期走平，停止明显下行 | `abs(MA250[t]/MA250[t-60]-1) ≤ 1%`；并且过去 500–750 根内 MA250 下行/走平、现价处于该区间价格分位 ≤ 30% | 日 K ≥ 750 根 |
| **粘** | MA5/10/20/25/30（或 MA5/10/20/60）逐渐靠拢 | `max(MA5,MA10,MA20,MA60)/min(...) - 1 ≤ 5%`，持续 ≥ 5 个交易日 | 日 K |
| **翘** | 短期均线向上拐头 | `MA5[t] > MA5[t-5]` 且 `MA5 > MA10`，或 MA5 斜率由负转正 | 日 K |
| **穿** | **MA5 上穿 MA250（均线上穿，股价上穿不算）** | `MA5[t-1] ≤ MA250[t-1] and MA5[t] > MA250[t]`；辅助：`close > MA250`、突破量 `vol/MA20(vol) ≥ 1.5` | 日 K + 成交量 |
| **踩** | 突破后回踩年线获支撑 | 突破后 10 日内 `low ≤ MA250×1.02` 且收盘收回 `close ≥ MA250×0.98`；回踩期间不破位 | 日 K |
| **涨** | 回踩确认后再次放量上涨 | 回踩确认后 `close > 前收` 且 `vol ≥ MA5(vol)×1.2`，或收盘突破回踩前高点 | 日 K + 成交量 |

### 1.2 筛选与风控（文档一的补充条件）

| 项 | 文档表述 | 建议口径 | 数据现状 |
|---|---|---|---|
| 市值 | 参考 50 亿元以内 | `float_market_cap ≤ 5e9`（需先确认单位） | 表 `float_share_snapshot` 存在但 **O3 为 0 行**，需先跑 `czsc-mi sync-shares` |
| 股价 | 参考 10 元以下 | `close ≤ 10` | 日 K 直接可得 |
| 历史涨幅 | 过去几年没有已完成数倍涨幅 | `close[t] / close[t-750] ≤ 3` | 日 K 750 根可得 |
| 流动性 | 有一定成交量，不做长期无交易股票 | `MA20(amount) ≥ 5e7` 且近 20 日无连续停牌 | `amount` 列、`tradestatus`/`isST` |
| 不追高 | 股价不能离均线太远 | `close/MA250 - 1 ≤ 15%` 且 `close/MA5 - 1 ≤ 8%` | 日 K |
| 止损 | 收盘有效跌破 250 日线退出 | 三种口径待选：①收盘破线次日不收回；②破线幅度 ≥3%；③破线且底部结构破坏 | 日 K |

### 1.3 阶段状态机（五阶段）

`① 底部震荡换手 → ② 年线走平 → ③ 均线粘合翘头 → ④ 有效突破并回踩确认 → ⑤ 主升浪（MA5>MA10>MA20>MA60>MA250）`

输出建议仿照 `wave3` 的三态结论：`候选 / 观察 / 回避`，并给出当前阶段与"下一步动作"；不产生、不修改 `AnalysisResult.score`。

## 二、czsc_mi 现状对照

### 2.1 可直接复用的能力

| 现有能力 | 位置 | 复用方式 |
|---|---|---|
| MA(5/10/20/60/250/377/610)、MA 斜率、均线排列、金叉死叉 | `core/indicators.py` | 直接读函数做纯函数实现，注意它是 pandas 口径；策略层若要零依赖可像 wave3 一样用纯 Python 数组 |
| 纯规则模块范式：`DEFAULTS` 参数集中、`verdict` 三态、铁律/流程/仓位/免责声明 | `core/wave3.py` | **最佳模板**，新战法照此结构平行新增，不混淆口径 |
| 回踩确认 / 假突破判定 | `core/stage.py` | 思路可复用，但现有判定基于 VAP-ATR 上轨，**不是 MA250**，需新写年线版 |
| 全量本地日 K 读取（无 LIMIT）、BarSeries→dict | `services/wave3_scan.py::_daily_from_db` | 直接复用取数函数，2000 根/票已覆盖 2–3 年需求 |
| 扫描时挂载策略、`json_set(payload_json,'$.wave3',...)` 写回 | `services/streaming_scan.py` | **现成的落库链路**，新字段照此挂 `$.yearline_wave` |
| 报告详情 slim 白名单 | `services/scan.py::_SLIM_OBJECTS` | 加新键即可在详情页拿到字段（历史上 W159/W176 两次踩过漏键坑） |
| 表格列、信号过滤 | `apps/web/views/scan.py` | 加列 + `SCAN_SIG_OPTIONS` 加信号项 |
| Excel 汇总/详情列 | `apps/reports/excel_report.py` | 加 `SUMMARY_COLS` 与 `_detail_flat` 列 |
| MA 原子条件 + 飞书通知 | `services/watch_engine.py`、`watch_view.py` | 可表达 `MA5 golden MA250`（n=5,n2=250）、`MA above 250`、`MA below 250`（止损提醒） |
| 股本/市值快照 | `store/_repos/share_repo.py` | 表已就绪，O3 需先同步数据 |

### 2.2 关键缺口

1. **没有 MA250 专用策略模块**：走平、粘合、翘头、低点抬高、均线级上穿、年线回踩、不追高均无判定。
2. **没有筛选层**：市值/价格/历史涨幅/流动性过滤不在任何策略里。
3. **止损规则缺失**：现有 `stage.py` 的"回踩确认"锚定 VAP-ATR 上轨，不能当作跌破年线的止损信号。
4. **展示链路未打通**：Web 表格、个股详情、Excel、信号过滤均无该战法字段。
5. **观测条件表达力不足**：只能配 MA/MACD/BIAS 原子条件（AND/OR），无法表达"年线走平 + 均线粘合 + 回踩确认"这种结构化组合。

## 三、推荐实现方案

### 3.1 方案选择

- **方案 A（推荐）**：新增独立纯规则模块 `core/yearline_wave.py`，完全复用 `wave3` 的扫描挂载链路与展示链路。两套战法平行、互不覆盖。
- 方案 B（最小改动）：只用现有观测条件配 `MA5 golden MA250` + `MA above 250`。零代码，但**覆盖不全**（无走平/粘合/回踩/涨幅/不追高）。
- 方案 C（不推荐）：塞进 `wave3.py`。会把两套不同战法的口径混在一起，后续维护与回测都无法对账。

### 3.2 文件改动清单（方案 A）

| 文件 | 动作 | 内容 |
|---|---|---|
| `mystery/core/yearline_wave.py` | 新增 | 纯规则、零 IO、JSON 可序列化；`DEFAULTS` 集中参数；六要素判定 + 五阶段状态机 + `verdict` + 止损价 + 仓位 + `DISCLAIMER` |
| `mystery/services/yearline_wave_scan.py` | 新增 | 复用 `_daily_from_db`；加市值/价格/涨幅/流动性筛选；`scan_yearline_wave()` 独立扫描 |
| `mystery/services/streaming_scan.py` | 改 | 在 `_wave3_one` 旁挂 `_yearline_one`，写 `d["yearline_wave"]`，`json_set` 回 `payload_json` |
| `mystery/services/scan.py` | 改 | `_SLIM_OBJECTS` 加 `yearline_wave`（否则详情恒空） |
| `mystery/core/scan_signals.py` | 改 | `classify()` 加稳定键，`filter_by_signal()` 加映射 |
| `mystery/apps/web/views/scan.py` | 改 | 表格加"250战法/阶段"列；`SCAN_SIG_OPTIONS` 加信号 |
| `mystery/apps/reports/excel_report.py` | 改 | 汇总列 + 个股详情补充列（与 W177 的 MACD 列同模式） |
| `mystery/apps/cli.py` | 改 | 新增 `yearline-wave` 子命令，仿 `_cmd_wave3` |
| `mystery/services/watch_engine.py` / `watch_view.py` | 改（可选） | 扩展 metric 支持 `strategy=yearline_wave` + 阶段条件，实现组合条件飞书通知 |
| `tests/test_yearline_wave.py` | 新增 | 纯函数单测 + 端到端 payload 落库/还原 |
| `scripts/backtest_yearline_wave.py` | 新增（建议） | 用本地 2000 根历史做样本验证（文档明确要求回测） |

### 3.3 数据流

```
本地日K(取近750根) ──► yearline_wave.evaluate() ──► payload["yearline_wave"]
        ──► scan_results.payload_json ──► slim 白名单 ──► Web 表格 / 详情 / Excel / 信号过滤
        ──► 观测条件（strategy metric）──► 飞书通知
```

### 3.4 建议的核心函数（纯函数）

```python
DEFAULTS = {"FLAT_WIN":60, "FLAT_TOL":0.01, "CLUSTER_MAX":0.05,
            "CLUSTER_DAYS":5, "UP_WIN":5, "PULLBACK_DAYS":10,
            "VOL_EXPAND":1.5, "CHASE_MAX":0.15, "MAX_CAP":5e9,
            "MAX_PRICE":10.0, "MAX_GAIN_3Y":3.0, ...}

assess_yearline_flat(bars) -> dict      # 平：斜率+历史分位
assess_ma_cluster(bars) -> dict         # 粘：均线离散度+持续天数
assess_short_turn_up(bars) -> dict      # 翘：MA5 拐头
detect_ma5_cross_ma250(bars) -> dict    # 穿：均线级上穿+放量
assess_pullback(bars) -> dict           # 踩：回踩年线支撑
assess_resurge(bars) -> dict            # 涨：回踩后再放量
evaluate(bars, filters=None) -> dict    # 编排 → verdict/stage/checklist/stop/position
```

## 四、数据可行性与缺口

| 项 | 核实结果 |
|---|---|
| 日 K 深度 | O3 每票 **2000 根**（2018-08 至今），5590 票、约 919 万行 → 完全满足 250 线 + 2–3 年横盘 |
| 取数方式 | `load_kline()` 无 LIMIT，`_daily_from_db` 直接返回全量；建议策略层只读近 750 根控制内存 |
| 复权口径 | `MarketDataClient` 默认 `adjust='qfq'`（前复权），适合均线技术分析 |
| 成交量/成交额 | `volume`、`amount` 列齐备，可算放量 |
| 市值 | 表结构有 `float_share_snapshot.float_market_cap`，但 **O3 当前 0 行** → 需先执行 `czsc-mi sync-shares`，否则市值过滤只能软降级为"未知" |
| 财务配合 | `stock_financial_data` 仅 2 行；文档强调"主升浪需基本面/行业资金配合"，若要加该腿需走在线补齐或回填 |
| ST/停牌 | `isST`、`tradestatus` 字段可用，建议在筛选层直接排除 |

## 五、待确认的口径（需你拍板后我才能动手）

1. **两份文档略有差异**：文档一要求 `MA5 上穿 MA25` **且** `MA5 上穿 MA250`；文档二只要求 `MA5 上穿 MA250`，并强调"股价上穿不算"。建议：上穿 MA250 为硬条件，上穿 MA25 为软条件。
2. **"走平"阈值**：MA250 60 日变动 ≤1% 是否合适？（也可按斜率绝对值 ≤ 0.5%/月）
3. **粘合均线组**：用 MA5/10/20/60（文档二）还是 MA5/10/20/25/30（文档一）？离散度阈值 5% 还是 8%？
4. **市值/股价是硬过滤还是软偏好**：文档自己也说"低价≠便宜、小市值有风险"。若设硬过滤，O3 需先补股本快照。
5. **止损"有效跌破"定义**：收盘破线次日不收回 / 破线 3% / 破线且底部结构破坏？
6. **呈现位置**：并入现有扫描表格与 Excel（推荐），还是独立 Web 页面 + 独立 CLI？
7. **是否要回测验证**：文档明确"必须经过历史回测和模拟交易验证"；建议先做 `backtest_yearline_wave.py` 再上生产。

## 六、风险与工作量估计

- **主观性/过拟合**：六字口诀是定性描述，量化阈值需在样本上验证；历史成功案例存在幸存者偏差（文档已提醒）。
- **性能**：每票读 750 根日 K 比 wave3 当前 120 根回看大；5590 票全量扫描需评估耗时，建议先限定自选股或 `--limit`。
- **数据质量**：O3 的 `adjustflag` 全为 NULL，实际复权口径依赖导入源；若混用复权/不复权数据，均线会失真。
- **口径漂移**：新战法字段一旦进 payload，就必须同步进 slim 白名单、Web、Excel、信号过滤——否则会重演 W159/W176/W177 的"字段恒空"问题。

粗估：核心规则模块 1 天、扫描与展示集成 0.5 天、回测脚本 0.5 天、四机部署与验证 0.5 天（不含确认等待与阈值调优）。

## 七、结论

推荐**方案 A**：独立 `core/yearline_wave.py` 纯规则模块 + 复用 `wave3` 已验证的扫描落库链路、slim 白名单、Web/Excel 展示链路；先做核心模块与独立 CLI，用本地历史回测校准阈值，确认后再接入扫描与飞书通知。

本次仅输出分析，**未修改任何代码**。

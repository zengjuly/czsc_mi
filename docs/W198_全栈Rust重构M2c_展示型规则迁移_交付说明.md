# W198 全栈 Rust 重构 M2c —— 展示型规则迁移交付说明

## 一、结论

M2c 已在 O3 隔离开发工作区完成，并推送 GitHub `rust_main`（commit `dd82091`，`bf200d1..dd82091`）。
在 M2a 指标层、M2b 评分链之上，把 4 类**不进综合评分的展示型规则**迁到 Rust `mystery-core::display`，
对 3 只金标股逐字段对齐 Python 真实函数输出，全部通过。本地 / O3 / 远端三处 HEAD 一致、工作区干净。

## 二、迁移范围

| 规则 | Python 来源 | Rust 实现 | 对拍内容 |
|---|---|---|---|
| 多周期方向因子 | `multi_period.py` | `period_direction` / `compute_multi_period_factor` / `apply_factor` | 月/周/日方向、斜率、基线权重、同向加分、逆势降权、因子说明、因子应用（含否决不复活） |
| 换手 / 风格标签 | `turnover_tag.py` | `turnover_tag` / `style_tag` | 6 档换手分档边界 + 情绪/趋势/混合/未知风格 |
| 自适应 VAP-ATR 平台 | `platform.py` | `analyze_platform`（含 `cn_poc` 50-bin 成交量加权 POC） | POC / 上下轨 / ATR / 突破信号 / 自适应周期三参数 |
| 阶段识别 | `stage.py` | `analyze_stage`（含全序列 POC） | 6 阶段判定、置信度、10 项 metrics |

## 三、对拍结果

3 只金标股（贵州茅台 / 平安银行 / 中国船舶）全部逐字段通过：

| 股票 | 多周期基线 | 同向加分 | 平台 POC | 平台突破 | 阶段 |
|---|---|---|---|---|---|
| sh600519 | 0.70 | 4 | 1307.38 | 否 | 震荡(0.50) |
| sz000001 | 1.15 | 12 | 11.27 | 否 | 震荡(0.60) |
| sh600150 | 1.00 | 0 | 33.00 | **是** | 震荡(0.60) |

- `cargo test --workspace --release` 全通过：core 单测 5 + display_gold + indicators_gold + score_gold + server/web 编译。
- 无编译 warning。

## 四、两个关键攻坚点

1. **Python `round()` 语义**：`round(68.35, 1) = 68.3`，而 `(x*10).round_ties_even()/10` 因二次舍入得 68.4。
   改用 `format!("{:.*}", n, x).parse()` 复刻 Python 基于真实二进制值的 half-to-even，逐位一致。
2. **f-string 浮点格式**：Python `f"{1.0}"` 输出 `1.0`，Rust `{}` 输出 `1`。因子说明里的基线权重字符串需显式保留 `.0`。

## 五、验证与合规

- 全程 `nice -n 19` + `CARGO_BUILD_JOBS=2` 低优先级编译，不抢占 O3 资源。
- O3 现有 Streamlit Web 仍 HTTPS 200，未停服、未改动。
- 仍**不在 O2 开发**；所有推送统一走 O3 的 deploy key（本地沙箱直连 GitHub 443 超时）。
- 基准由本地调用真实 `multi_period` / `turnover_tag` / `platform` / `stage` 函数离线生成，公式零改动。

## 六、下一步（M3）

迁 services（扫描 / 同步 / 日报）+ Web 全功能，Web 在 O2 部署切流、下线 Streamlit。
这是全栈重构的最后一大块，涉及数据访问层、API、前端页面与生产切流，建议单独规划验证方案。

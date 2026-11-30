# W196 交付说明：czsc_mi 全栈 Rust 重构 M2a（指标层迁移 + pandas 金标逐字节对拍）

> 执行时间：2026-11-28 · 分支：`rust_main`（基线 M1 @ 8e017af）
> 开发主阵地：**O3 隔离工作区** `/home/ubuntu/czsc_rust_dev`（仍不在 O2 开发，不影响 O3 现有 Streamlit Web）
> 最终 Web 部署目标：O2（本轮为计算核心迁移，尚未切流）

## 一、本轮目标与结果

把 Python `mystery.core.indicators.enrich_indicators()` 的全部 **45 个数值列**迁到 Rust `mystery-core::indicators`，并要求对 3 只金标股逐字节对齐 pandas 3.0 的输出。

- **结果：97650 个值（3 股 × 45 列 × ~728 行）全部精确匹配，0 偏差。**
- 全 workspace 编译测试通过（core 3 单测 + 1 金标对拍；server/web 编译不受影响）。
- 从 O3 提交并推送 GitHub：`a8a9649`（`8e017af..a8a9649 rust_main`）。

## 二、实现内容

```
rust/crates/mystery-core/
  src/indicators.rs        # 45 列指标层 + Inputs/IndicatorOutput + pandas 语义工具
  tests/indicators_gold.rs # 金标对拍（3 股 × 45 列）
  tests/fixtures/          # 离线基准（本地 pandas 生成，自包含输入+输出）
    indicators_*.json × 3 + manifest.json
  Cargo.toml               # dev-dep serde_json(feature=float_roundtrip)
```

覆盖列：MA5/10/20/60/250/377/610、MA斜率、均线排列、多头排列强度、均线信号、突破信号、MACD/信号/柱/面积、RSI 及三类信号、趋势强度及其归一化、量比、换手率均值/变化率/相对位置、价格变化率 1/5/10/20 日、加速度、动能、相对强度、波动率、量价配合度、OBV 及信号、成交量信号/突破信号。

## 三、三个关键技术攻坚（决定了"逐字节"能否达成）

| # | 问题 | 现象 | 根因 | 修复 |
|---|---|---|---|---|
| 1 | 滚动均值口径 | 金叉/排列等枚举列在边界点翻转（差 1.0） | 朴素「累加-减」有 ~1e-14 漂移；MA5≈MA10 时严格比较翻转 | 精确复刻 pandas cython `roll_mean`：**双 Kahan 补偿器**（add/remove 分离）+ `neg_ct` 全正/全负修正 + `num_consecutive_same_value` 全同值修正 |
| 2 | 浮点运算重排防御 | Kahan 末位不稳 | release/LTO 下 LLVM 可能重排减法结合顺序 | 用 `#[inline(never)]` + `std::hint::black_box` 锁定 Kahan 每步中间值 |
| 3 | **JSON 解析 1 ULP 误差** | 同一十进制串 Rust 与 Python 解析差 1 ULP，枚举比较再翻转 | serde_json 默认快速解析非正确舍入 | dev-dep 启用 `serde_json` 的 `float_roundtrip` feature，保证 f64 精确往返 |

> 关键教训：对拍中"数值列用相对容差通过"不代表"枚举列安全"——均线排列/金叉/RSI 穿越这类严格比较，1 ULP 之差就是 ±1.0。必须让浮点**逐位**一致，包括测试基准的反序列化精度。

## 四、验证记录（O3 隔离，低优先级编译）

```
source ~/.cargo/env
cd /home/ubuntu/czsc_rust_dev/rust
export CARGO_NET_OFFLINE=true CARGO_BUILD_JOBS=2
nice -n 19 cargo test --workspace --release
# core 单测 3/3 ok；indicators_match_pandas_gold ok；server/web 编译 ok
```

- 编译全程 `nice -n 19` + `CARGO_BUILD_JOBS=2`，未抢占现有服务资源。
- O3 现有 Streamlit Web 未改动、未停服。
- 金标基准由本地 pandas 3.0 对 `enrich_indicators()` 离线生成，公式零改动。

## 五、提交

| commit | 内容 |
|---|---|
| `a8a9649` | M2a：指标层 45 列迁移 + 金标对拍（9 files, +727） |

已推送 `git@github.com:zengjuly/czsc_mi.git` 的 `rust_main`。

## 六、后续（M2b / M3）

- **M2b**：迁评分链（resonance 四维共振、scorer 综合评分、market_env、wave3 三浪、yearline 年线滤网），以 `gold_*.json` 的「综合评分/共振级别/真三振」为终态对拍目标。注意 MACD 存在两套口径（本轮已按 pandas 版实现，通达信 `(dif-dea)*2` 版在 lib.rs M1 `macd()` 保留）。
- **M3**：迁 services（扫描/同步/日报）+ Web 全功能，Web 在 O2 部署切流，下线 Streamlit。

## 七、常用命令

```bash
# O3 开发工作区
cd /home/ubuntu/czsc_rust_dev && source ~/.cargo/env
cd rust && export CARGO_NET_OFFLINE=true CARGO_BUILD_JOBS=2
nice -n 19 cargo test --workspace --release
# 单跑金标对拍
nice -n 19 cargo test -p mystery-core --release --test indicators_gold
# 提交推送（均在 O3）
cd /home/ubuntu/czsc_rust_dev && git add -A && git commit -m "..." && git push origin rust_main
```

> 注：本地沙箱无法直连 GitHub 443（fetch 超时），所有推送统一在 O3 用其 deploy key 完成；本地仅作开发/诊断与文档。

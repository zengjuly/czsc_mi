# W257b · 观测条件编辑改为结构化表单 UI（自测交付）

- 日期：2026-12-02
- 需求：用户反馈「观测条件没有提供编辑 UI，是文本的」——原页面条件编辑是一个 textarea 让用户手写 JSON 数组（`[{"metric":"macd","period":"daily","op":"golden",...}]`），标的也是 `代码|名称|类型` 文本行。
- 结论：条件已改为**结构化表单**（下拉选指标/级别/操作 + 参数按指标联动 + 即时校验 + 增删条件行），对齐原版 Streamlit `_cond_editor`；生产实测通过。

## 一、根因与关键 bug

原 `WatchRulesView` 的条件编辑：`<textarea>` 填 JSON 数组，易写错、无字段提示、无校验，错误只在保存时报 400。改造为结构化表单后，首次部署出现**整页搜索失效 + 添加按钮 DOM 错位**——根因是 Leptos `view!` 宏把属性值里的 `>=`/`<=` 当成标签边界：`disabled=move || cond_count.get() >= 8` 被解析成 `disabled="8"` 并把剩余 `= 8 on:click=...` 当文本渲染，连带破坏整个组件模板，导致「名称/代码/首字母查询」输入框失效。修复：模板内比较运算符改用 `==`/`.min()`/`.max()`（比较移到 Rust 表达式逻辑，不出现在 view! 属性/文本节点）。

## 二、实现（纯前端，2 个 commit）

| 文件 | 改动 |
|---|---|
| `mystery-web/src/main.rs` | ① 新增 `WrCondFields`（8 组信号，Copy 数组）+ `wr_ops/wr_op_label/wr_metric_label/wr_period_label/wr_parse_i/wr_build_cond`；② 条件 textarea 改为 `.wr-cond-list` 结构化表单：指标(ma/macd/bias)、级别(daily/weekly/30m/60m)、操作(按指标联动：ma=站上/跌破/金叉/死叉，macd=金叉/死叉/零轴上/零轴下，bias=大于/小于)、参数按指标切换（ma 金叉/死叉出现 N/N2，macd 出现 fast/slow/signal，bias 出现 N/阈值%）、理由输入；③ 增删条件行（1–8 条，与后端上限一致）；④ `on_save` 由 `wr_build_cond` 逐条构建并即时校验（字段/数值范围对齐后端 `wr_encode_payload`），错误在本页提示；⑤ `on_edit` 从详情反向载入结构化字段。 |
| `mystery-web/style.css` | 追加 `.wr-cond-*` 14 条样式（主题变量，深浅色自适应）。 |

## 三、自测

1. **单测（3 个全绿）**：`wr_ops_and_labels_match_legacy`（算子/标签对齐原版）、`wr_build_cond_maps_fields_by_metric`（ma 金叉→n+n2、ma 站上→仅 n、macd→n/n2/signal、bias→n+threshold 数值）、`wr_build_cond_rejects_invalid`（n<2、非法算子、signal>200、阈值>1000、非数字全部拒绝）。
2. **编译**：`cargo check -p mystery-web --target wasm32-unknown-unknown` 通过（19 个既存 warning）；O3 aarch64 `trunk build --release` EXIT=0，新 wasm `b8dcdbf5`、CSS `d0d0f0ce`（含 14 处 wr-cond）。
3. **生产浏览器实测（Playwright + 鉴权）**：
   - **搜索恢复**：个股分析页输入 `000690`（代码）与 `bxny`（首字母）均联想出「宝新能源（sz.000690）」，点联想加载出标题「宝新能源（000690.SZ） 2026-12-01」，JS 错误 0；
   - **结构化编辑器**：新增表单 1 条条件、3 个下拉、添加按钮 `disabled=false` 且 DOM 干净（无残留文本）；切 macd→参数显示 fast/slow/signal、算子 4 项；切 ma+金叉→参数显示 N/N2；添加后 3 条、删除后 2 条均正确；JS 错误 0。
   - 截图：`/workspace/W257b_结构化编辑器_修复后.png`。

## 四、CI / O3 部署

- 本地 commits：`355bbb6`（主体）→ `94ba3cc`（fix）→ O3 `3145545`→`9d9f6d6`（tree 均一致 `00c9849`/`d9b1acd`），format-patch 上传 + `git am` + push 远端 main `515f7a0..9d9f6d6`。
- CI run `46813173064`（#50，含 fix）**completed success**（GitHub API IP 限流，改用 Actions 列表页实时 JSON 解析状态）。
- O3 纯前端静态资源更新，server 无需重启，health 200；生产 dist 已加载新 wasm/CSS。

## 五、说明

- 标的输入仍是「代码|名称|类型」文本行（带首字母搜索联想），本次未改；用户诉求聚焦条件编辑的文本 JSON，已完整解决。如需标的也做 chip 化可另立需求。
- 本次改动同时修复了由 `>=`/`<=` 模板误解析引发的**搜索页回归**（用户中途反馈「输入名称/代码/首字母查询失效」），实为同一根因。

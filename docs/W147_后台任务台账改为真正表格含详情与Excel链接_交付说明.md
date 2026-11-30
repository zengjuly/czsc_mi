# W147：后台任务台账改为「真正的表格」+ 内嵌报告详情/Excel 下载链接

日期：2026-11-24　｜　仓库：`zengjuly/czsc_mi`　｜　提交：`9171750`（已推送 main）

## 一、你反馈的问题

> "后台扫描任务的表格呢？合并后要求是表格，里面包含报告详情链接和 excel 报告文件下载链接"

W143 交付说明承诺的是**一张统一的表格**，但你去页面上看却"找不到表格"。

## 二、根本原因（不是部署遗漏，是实现不符）

我核查了三机（O1/O2/ALT），代码 md5 完全一致、都部署了 W143，所以**不是某台机器没更新**。真正的问题是 W143 的渲染实现：

- `_render_merged_ledger()` 用的是 **`st.columns(...)` + `st.caption(...)` 一行行手工拼出来的"伪表格"**：
  - 表头是一排 `col.markdown("**任务**")`…
  - 每行数据是一排 `col.caption(value)`；
  - "详情"是一段很小的 markdown `<a>详情↗</a>`；
  - "Excel"是列内一个很窄的 `st.download_button("⬇")`。
- 这样渲染出来**视觉上是一行行零散的 caption + 小按钮，根本没有表格的形态**（无表格边框、无表头行、无 `<table>` 结构），也没有"表格里的链接列"。这就是你反复追问"表格呢"的原因——东西在，但长得不像表格。

## 三、本次改动

`mystery/apps/web/views/components.py`：

1. 新增纯函数 `merged_ledger_html(rows, at_tok, excel_resolver)` —— 输出**标准 HTML `<table>`**（`<thead>` 表头行 + `<tbody>` 数据行 + 边框/表头背景样式，支持横向滚动），末两列是可点击链接列：
   - **报告详情↗** → `?scan_job=<ID>&at=<TOKEN>`，`target="_blank"` 新标签页直达扫描结果详情页；
   - **Excel下载** → 由 `excel_resolver` 决定：
     - 有 W98 落盘报告：`/reports/<urlencoded 文件名>` 静态直链，带 `download` 属性，点一下直接下载 xlsx（O2 nginx alias `output/`、O1 反代 O2、ALT alias `output/`，均已验证 200）；
     - 无落盘报告：回退到详情页 `?scan_job=<ID>`（文案"生成Excel↗"），详情页可按当前结果现场生成并下载。
   - 所有动态文本做 HTML 转义，避免注入。
2. `_render_merged_ledger()` 改为调用 `merged_ledger_html()` 并用 `st.markdown(..., unsafe_allow_html=True)` 渲染，`merged_ledger_rows()`（合并逻辑）保持不变。
3. `tests/test_w147_ledger_table.py`：7 项单测（真表格结构、详情链接带 token、Excel 直链带 download 属性、无报告回退、无结果行无链接、HTML 转义、多行渲染）。

> 合并规则仍是 W143 的：后台任务 `bg_task_log` 与 `scan_jobs` 按 `job_id` 关联、同 job 去重、未关联 job 补入，按启动时间倒序最多 30 行。

## 四、验证结果

| 项 | 结果 |
|---|---|
| W147 单测 7 项 | ✅ 全部通过 |
| W143 合并纯函数单测 | ✅ 原有逻辑未动 |
| 真实生产库渲染（zz：logs 16 + jobs 16 → 23 行） | ✅ `<table>`/`<thead>` 齐全；报告详情↗ ×16、Excel 直链 ×2、生成回退 ×14 |
| Excel 静态直链 `/reports/` | ✅ O2 实测 200（文件名中文 URL 编码正确） |
| 四机 components.py md5 | ✅ 一致 `351ba5a3...` |
| 三机重启后 Web health | ✅ O1/O2 `:18602/_stcore/health` 200、ALT `:18601` 200；三个对外入口 O1/O2 `https://:18601/`、ALT `https://:25825/` 均 200 |
| 代码加载时序 | ✅ 三机 Web 进程启动时间（09:39~09:40）均晚于文件修改时间（09:34） |

## 五、部署与重启方式

| 机器 | 代码路径 | 重启方式 |
|---|---|---|
| zz（真相源） | `/home/ai/ai_runner/stock/czsc_mi` | 提交推送 main |
| O1 | `/home/ubuntu/stock/czsc_mi` | `systemctl --user restart czsc-mi-web.service` |
| O2 | `/home/ubuntu/stock/czsc_mi` | `systemctl --user restart czsc-mi-web.service` |
| ALT | `/opt/stock/czsc_mi` | kill streamlit 进程，`alt-supervisor.sh` 20s 内自动拉起（source `.stockrc`） |

各机原文件备份为 `components.py.bak.w147`。

## 六、用户侧效果

打开"全市场扫描"或"系统状态"页的**任务台账**区块，现在是**一张真正的表格**：

| 任务 | 状态 | 交易日 | 范围 | 成功 | 失败 | 耗时 | 启动时间 | 报告详情 | Excel下载 |
|---|---|---|---|---|---|---|---|---|---|
| … | ✅ 完成 | 2026-11-19 | 自选股 | 247 | 3 | 42.5s | 11-19 … | **报告详情↗** | **Excel⬇** / 生成Excel↗ |

- 每行"报告详情↗"点开是新标签页的扫描结果详情（含信号过滤）；
- 每行"Excel下载"：有落盘报告的 job 直接下载 xlsx，无落盘的进详情页现场生成下载；
- 失败/中断留痕行没有结果，这两个单元格显示"—"。

效果预览文件：`/workspace/W147_台账表格效果预览.html`（用 zz 真实生产库数据渲染，可直接用浏览器打开查看表格形态）。

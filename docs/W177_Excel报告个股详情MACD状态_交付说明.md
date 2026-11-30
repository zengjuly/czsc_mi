# W177 Excel 报告个股详情补 MACD 状态 交付说明

## 一、需求

用户反馈：**Excel 报告中个股详情没有 MACD 状态**。

## 二、根因定位

| 环节 | 情况 |
|---|---|
| 数据本身 | 完整。O3 job#3 样本：`macd = {'30m': {'state':'死叉','dif':-0.2416,...}, '60m': {'state':'金叉',...}}`，`above_5w` 也有值 |
| Web 扫描表格 | 已展示（`scan.py` 的 `MACD30`/`MACD60`/`5周线` 三列，W139/W159 修复） |
| Excel 导出 | **从未读取** `above_5w` / `macd`：`excel_report.py` 的 `_flat`（汇总列）与 `_detail_flat`（个股详情补充列）都没有对应字段 |
| 范围 | 修改前本地副本与 O3 文件逐字节一致（diff 确认），属长期遗漏，非单机问题 |

## 三、改动内容

文件：`mystery/apps/reports/excel_report.py`（+42 行）

1. **汇总页新增 3 列**：`5周线`、`MACD30`、`MACD60`，插在「最新价」之后。
2. **新增纯函数** `_five_week_text` / `_macd_state_text`：与 Web 的 `_five_week_cell` / `_macd_state_cell` 完全同口径（读 `macd[freq]['state']`），只读 payload、不取数、不重算。
3. **个股详情新增「MACD状态」分区**：`MACD.30m状态/DIF/DEA/柱/时间`、`MACD.60m状态/DIF/DEA/柱/时间` 共 10 列；`_SECTION_PREFIX` 增加 `MACD状态 → MACD.` 防止跨段重名冲突。
4. **新增测试** `tests/test_w177_excel_macd.py`（6 项）：纯函数、扁平行、明细列、端到端 xlsx、旧任务降级为 `—`。

CLI 日报 `write_excel` 与 Web 下载 `excel_bytes` 共用 `_build_buffer`，两条链路同时生效。

## 四、验证结果

| 项目 | 结果 |
|---|---|
| W177 新增测试（O3 venv） | ✅ 6 passed |
| Excel/报告相关回归（8 个测试文件，O3 venv） | ✅ 49 passed |
| W90 URL 断言 | ⚠️ 1 failed：`test_stock_detail_url_builds_and_configurable` 因 O3 的 `.stockrc` 注入 `MYSTERY_WEB_BASE_URL`（W169 既定配置），非本次改动引入；其余环境无此问题 |
| 真实数据端到端（O3 job#3） | ✅ 新列齐全：TCL科技 MACD30=死叉/MACD60=死叉；华数传媒 死叉/金叉；中联重科 金叉/金叉 |
| 样例 Excel | ✅ 30 只真实标的、132 列，含 13 个 MACD/5周线相关列 |
| 四机代码一致性 | ✅ grep W177=5 处、py_compile 通过（O3/O2/ZZ/ALT） |
| 四机 Web 健康 | ✅ 均 200（O3/O2/ZZ/ALT 已重启加载新代码） |

## 五、部署与提交

- GitHub `zengjuly/czsc_mi` main：commit **`6371041`**（`f006634..6371041`），已推送。
- 四机统一部署，原文件备份为 `excel_report.py.bak.w177_*`。
- Web 重启方式：O3 `start_web.sh`（端口 18601）、O2/ZZ `systemctl --user restart czsc-mi-web`、ALT `start_web.sh`（以空 bashrc 绕过缺失的 `/opt/.bashrc`）。

## 六、注意事项

- **历史落盘的 Excel 不会自动回填**：`扫描报告_job*.xlsx` 是扫描时生成的静态文件，需进扫描详情页现场下载或重新扫描才会带 MACD 状态列。
- 旧任务 payload 无 `macd`/`above_5w` 时，新列显示 `—`，不会报错。
- 样例文件 `W177_Excel报告MACD状态样例.xlsx` 由 O3 job#3 前 30 只真实数据现生成，用于直观核对列位置与取值。

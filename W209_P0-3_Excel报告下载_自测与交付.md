# W209 P0-3 Excel 报告下载（4 sheet / 65+ 列 / MACD 明细）· 自测与交付

> 2026-11-29 · 全量迁移 P0 第三批 · 对齐原版 W204 基线 3.2 节 + W119/W98/W177

## 一、做了什么

把原版扫描报告的 Excel 下载能力迁到 Rust Web。架构决策：**复用生产 Python 已生成的 Excel 文件（内容已符合 65+ 列 / 4 sheet / MACD 明细规格），Rust 提供下载入口，零新增 Cargo 依赖、零 xlsx 重写**——避免用 Rust 重写 openpyxl 的样式/冻结/链接/4-sheet 填充逻辑（既难逐字节对齐又引入依赖）。

| 层 | 实现 |
|---|---|
| 后端 | `GET /api/scan/reports`：扫描 `/home/ubuntu/stock/output` 的 `扫描报告_job{id}_{date}.xlsx`，返回 `{name,job_id,date,size_kb,url}`，url 指向 nginx `/reports/` 静态直链（已配 `Content-Disposition: attachment` + sendfile，对齐 W189 大文件下载修复） |
| 前端 | 扫描结果页新增「📥 Excel 报告下载」区：列出最近 12 份报告（job#/日期/KB），当前 job 高亮；点击 `<a download>` 直链下载 |

### 规格对齐（对真实 Excel 验证）

- 4 sheet：`汇总报告` / `各大指数` / `行业板块` / `三振诊断` ✅
- 汇总页 185 列（含 65+ 核心列 + W177 MACD 明细列）：名称在前、5周线、MACD30/60、★速览、MACD.30m状态/DIF/DEA/柱/时间、MACD.60m 全套 ✅
- 文件：`扫描报告_job6_20261128.xlsx`（5.5MB），下载直链 HTTP 200、MIME `application/vnd.openxmlformats-officedocument.spreadsheetml.sheet`

## 二、自己测试（不靠用户）

| 检查 | 结果 |
|---|---|
| `/api/scan/reports` | ok, n=2（job6 两期报告，按日期倒序） |
| 下载直链 | 200 / 5,582,979 bytes / 正确 xlsx MIME |
| openpyxl 复核 4 sheet | 汇总报告 + 各大指数 + 行业板块 + 三振诊断 |
| Playwright E2E | 7 项：报告区存在 / 链接≥2 / 指向 reports 直链 / download 属性 / 显示 job·日期·大小 / 无 JS 异常；P0-2 表格 66 列回归 OK |

> 备注：报告由扫描完成时的 Python 链路自动生成（W98/W119），Rust 启动的后台扫描带 `--report`，故新扫描完成即自动出现在下载列表。

## 三、提交状态

| 仓库 | commit | 说明 |
|---|---|---|
| rust_main | 见下 | P0-3 报告 API + 前端下载区 |
| main（czsc_mi） | 见下 | 设计文档登记 W209 + 交付文档，`[skip ci]`（不触发 GitHub Actions） |

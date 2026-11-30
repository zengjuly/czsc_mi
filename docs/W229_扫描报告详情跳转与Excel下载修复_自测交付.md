# W229 扫描报告详情跳转进首页 + Excel 下载入口不可见 —— 修复与自测交付

> 时间：2026-11-30 · 目标机：O3（`o3.zzhappyxiaowu.dpdns.org`，纯 Rust 根路径）
> 用户诉求原文：**「扫描报告 的 点击详情 进的是首页不是详情页，也找不到他的excel下载入口」**

## 一、结论（先看这里）

| 项 | 结果 |
|---|---|
| 根因 | 前端残留 3 处 `/rust/?` 硬编码；nginx `location = /rust/` 精确匹配 301 到 `/` 时**丢弃 query string**，路由读不到 `scan_job`/`stock` 参数而停留首页 |
| 详情跳转 | ✅ 修复：3 处改为根路径 `/?`，"查看详情↗"和"详情↗"均直达正确详情页（新标签） |
| Excel 下载入口 | ✅ 本就存在（在详情页内），跳对页即可见；两份报告直链 200 / 5.5MB |
| 旧书签兼容 | ✅ `/rust/?scan_job=6` 301 → `/?scan_job=6`（query 保留） |

**访问地址（不变）**：`https://o3.zzhappyxiaowu.dpdns.org`

## 二、根因分析

W228 把站点从 `/rust/` 前缀切到根路径后，前端仍有 3 处详情链接硬编码 `/rust/?`（`mystery-web/src/main.rs`）：

| 行 | 位置 | 用途 |
|---|---|---|
| 641 | 扫描结果表「详情↗」 | 跳个股完整明细 `?stock=CODE` |
| 921 | 扫描详情页结果表「详情↗」 | 跳个股完整明细 |
| 1097 | 扫描任务台账「查看详情↗」 | 跳扫描详情 `?scan_job=ID` |

nginx 有两条 `/rust/` 规则，`location = /rust/`（精确匹配）优先：

```nginx
location = /rust/ { return 301 /; }          # 精确匹配，命中 /rust/?scan_job=6
location /rust/   { return 301 /$is_args$args; }
```

`return 301 /;` **不带 `$is_args$args`**，跳转时 query 被丢弃：`/rust/?scan_job=6` → `/`（无参数）→ 首页。前端 `AppCtx` 路由读不到 `scan_job`/`stock`，保持默认 `Tab::Indices`，所以"点详情进首页"。

Excel 下载入口本就渲染在**扫描详情页内**（`scan_reports_handler` 返回 `/reports/扫描报告_job*.xlsx` 列表，直链 200）。因为跳错页，用户自然看不到入口。报告文件本身完好：`/api/scan/reports` 返回 job6 的两份 xlsx（20261127/20261128，5.0/5.5MB），直链下载 200、5,582,979 字节。

## 三、修复内容

1. **前端 `crates/mystery-web/src/main.rs`**：3 处 `/rust/?` → `/?`，详情链接直接走根路径，不再依赖 nginx 301：
   - `format!("/?stock={}", ...)`（641、921 行）
   - `format!("/?scan_job={}", jid2)`（1097 行）
2. **nginx `/etc/nginx/sites-available/o3-czsc`**：两条 `/rust/` 规则都改为 `return 301 /$is_args$args;`，保留 query（旧书签兼容双保险）；同步归档到 `deploy/nginx/o3-rust-only.conf`。
3. **重新构建**：`trunk build --release --dist dist`，新 hash `mystery-web-85e2ad4ab00fc01b_bg.wasm` / `mystery-web-582381127030cbd1.js`；`nginx -t` PASS + reload。

## 四、自测验证

| 检查项 | 结果 |
|---|---|
| `GET /?scan_job=6` | 200；无头浏览器渲染「扫描任务详情（独立页）」、结果表数据（job#3~6） |
| 详情页 Excel 入口 | 可见「Excel 报告：」+ `扫描报告_job6_20261127.xlsx` / `扫描报告_job6_20261128.xlsx` |
| `GET /?stock=sh.600519` | 200；渲染「个股完整明细」+ 600519 数据 |
| 旧路由 `/rust/?scan_job=6` | **301 → `/?scan_job=6`**（query 保留） |
| xlsx 直链 `/reports/扫描报告_job6_20261128.xlsx` | 200，5,582,979 字节 |
| 新 wasm/js 资源 | 200 |

## 五、提交

- 主仓 `czsc_mi`（main）：`DESIGN_DOCUMENT.md` 第十三章 20→21 份，插入 W229 条目，**带 `[skip ci]`**。
- Rust 仓（rust_main）：`mystery-web/src/main.rs` 3 处修复 + `deploy/nginx/o3-rust-only.conf` 更新，**带 `[skip ci]`**。

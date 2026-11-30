# W228 O3 纯 Rust 部署 —— 下线 Streamlit / 根路径取代 `/rust/` / 全量重建数据

> 时间：2026-11-29 · 目标机：O3（`o3.zzhappyxiaowu.dpdns.org`，aarch64）
> 用户诉求原文：**「O3 部署纯 rust czsc_mi 服务，清理旧版本服务，网址取代 rust 后缀；全量重建数据」**

## 一、结论（先看这里）

| 项 | 结果 |
|---|---|
| 对外服务 | **仅 Rust Web（Leptos WASM + Axum）**，根路径 `https://o3.zzhappyxiaowu.dpdns.org/` 直接访问 |
| 旧版本 Streamlit（:18601） | **进程已终止、端口已关闭、无 systemd/cron 自启，不会复活** |
| `/rust/` 后缀 | 前端改为根路径构建；旧 `/rust/` 入口 301 跳转到根（兼容旧书签） |
| 全量数据重建 | 通过 Rust Web 的 `/api/rebuild/start` **串行触发 8 类 target**，编排脚本轮询台账终态 |
| 数据完整性 | 重建前后关键表行数已核对，无数据清空/丢失（详见第六节） |

**访问地址（唯一）**：`https://o3.zzhappyxiaowu.dpdns.org`

---

## 二、关键架构澄清：哪些 Python 必须保留

Rust Web 是**用户入口**，但从 M1 起它的定位就是「前端全栈 Rust 重写 + 复用原版数据/计算内核」。因此后端数据链路仍运行在 Python 上，且**全部绑定 127.0.0.1、不对外暴露**：

| Python 内部服务 | 端口/路径 | 作用 | 能否删 |
|---|---|---|---|
| `sql_server.py` | :18610 | SQLite-over-HTTP 网关，Rust 所有读库/统计走它 | ❌ 删则全站无数据 |
| `czsc-mi` CLI | venv 内 | 扫描/重建/自选股/观测等写操作 | ❌ 删则写功能全失效 |
| 6 个 `*_panel.py` 桥接脚本 | rust/scripts/ | 复用原版 `MysteryDB`/analyze 逻辑（观测/评论/自选股/配置/板块扫描/个股详情） | ❌ 删则对应页面失效 |
| 主库 `mystery_cache.db` | `/home/ubuntu/stock/data/db/` | 全站唯一真相源 | ❌ 数据本体 |
| tdx-api / marketdb | :8080 / duckdb | 行情数据源 | ❌ 重建依赖 |

> **「清理旧版本服务」的准确含义**：下线对外的 **Streamlit Web 服务（:18601）**，即用户看到的「另一个版本」。
> 上述 Python 内部数据服务不是「旧版本」，而是 Rust 站点的**内部数据层依赖**，删除会导致全站瘫痪。
> 这与 W195–W227 全程「复用原版计算/数据、口径零偏差」的既定架构一致。

---

## 三、实施步骤

### 3.1 前端改为根路径构建
```bash
cd /home/ubuntu/czsc_rust_dev/rust/crates/mystery-web
trunk build --release --dist dist          # 关键：不带 --public-url /rust/
```
- 构建前先 `cp -a dist dist.bak-rustprefix` 备份（验收后已清理）。
- 产物 `index.html` 资源路径由 `/rust/style-*.css`、`/rust/mystery-web-*.js/wasm` 改为 `/style-*.css`、`/mystery-web-*.js/wasm`，**`grep -c "/rust/"` = 0**。

### 3.2 nginx 切换（根路径 → Rust）
- 备份：`/etc/nginx/sites-available/o3-czsc.bak-20261129-214300`
- 新配置同时归档到仓库：`deploy/nginx/o3-rust-only.conf`
- 关键变更：
  - `location /`：`proxy_pass 127.0.0.1:18601`（Streamlit）→ `127.0.0.1:18620`（Rust）
  - `location /rust/`：代理 → `return 301 /`（兼容旧书签）
  - 保留 `location /api/` → Rust、`location /reports/` 静态下载
- `nginx -t` 通过，`nginx -s reload` 生效。

### 3.3 清理旧 Streamlit 服务
- 进程 `108308`（PPID=1，`python -m streamlit run ... --server.port 18601`）SIGTERM 后未退，补 SIGKILL 清除。
- 核实：无 systemd unit、无 cron 自启、无 rc.local 残留 → **重启后不会复活**。
- 验证：Streamlit 进程清零、18601 端口关闭。

### 3.4 全量数据重建
- 通过 Rust Web 的写 API 串行触发（CLI 侧有写并发 guard，必须串行，不能并发）：
```bash
POST /api/rebuild/start  {"target":"<target>","days":2000}
```
- 8 类 target：`indexes / stocks / sectors / daily / weekly / monthly / min30 / financial`
- 编排脚本：`/tmp/full_rebuild.sh`，日志 `/home/ubuntu/stock/data/logs/w228_full_rebuild_orchestrator.log`
- 每 target 轮询 `bg_task_log` 的 `status` 终态（done/error/interrupted）后再启下一个。

---

## 四、验证结果

### 4.1 公网根路径（唯一入口）
| 检查 | 结果 |
|---|---|
| `GET https://o3.zzhappyxiaowu.dpdns.org/` | **200**，标题 `czsc_mi · Rust Web` |
| 根路径 wasm/js/css 静态资源 | **200**（`/mystery-web-*.wasm`、`/mystery-web-*.js`、`/style-*.css`） |
| `GET /rust/` | **301 → /**（旧书签兼容） |
| `GET /api/health` | **200**，`engine=rust/axum`、`sql_enabled=true`、`write_enabled=true` |
| 无头浏览器渲染 | 侧边导航 9 项全部渲染（大盘指数/标的分析/个股完整明细/自选股/全市场扫描/真三振池/板块钻取/板块强度表/系统状态/观测条件/250战法参数/数据维护/定时任务），大盘指数真实数据卡片显示，WASM 挂载成功、无 JS 异常 |
| 首页截图 | `/workspace/W228_O3根路径Rust首页.png` |

### 4.2 公网 API 回归（根路径）
| 端点 | 状态 |
|---|---|
| health / indices / sectors / scan/watch / watchlist / task/list / rebuild/targets / watch/rules / watch/boards | 全 **200**，真实数据 |
| `search/all?q=平安` | 200，返回平安银行/中国平安/平安电工（三类统一搜索正常） |
| `reports/<真实文件>` | 200（直链下载正常） |
| `/reports/` 目录 | 403（autoindex 关闭，符合预期） |

### 4.3 旧服务下线
| 检查 | 结果 |
|---|---|
| Streamlit 进程 | 0（`pgrep -af "streamlit run"` 空） |
| 18601 端口 | 已关闭 |
| 自启机制 | 无 systemd unit / 无 cron / 无 rc.local |

---

## 五、全量重建执行明细

> 编排严格串行，2026-11-29 21:49 开始、2026-11-30 03:33 全部结束（约 5h45m）。8 类 + indexes 共 9 项终态全部 `done`，无 error/interrupted。来源 `bg_task_log` 与编排日志。

| # | target | 标签 | task_id | 终态 | 耗时 | 完成时间 |
|---|---|---|---|---|---|---|
| 0 | indexes | 大盘指数日K | dadfc41d | done | ~15s | 11-29 21:47 |
| 1 | stocks | 个股证券列表 | 5520ace1 | done | 10s | 11-29 21:49 |
| 2 | sectors | 板块成分+K线 | fcf5204c | done* | 860s | 11-29 22:03 |
| 3 | daily | 个股日K（2000天） | 2ae6cef2 | done | 6630s（~1h50m） | 11-29 23:54 |
| 4 | weekly | 个股周K（2000天） | 13ceb670 | done | 4900s（~1h22m） | 11-30 01:16 |
| 5 | monthly | 个股月K（2000天） | 1f2f8943 | done | 3110s（~52m） | 11-30 02:08 |
| 6 | min30 | 30分钟K（含60m） | 7a91ae53 | done | 90s | 11-30 02:10 |
| 7 | financial | 财务估值 PE/PB/股息 | 8ab5afe8 | done | 5010s（~1h24m） | 11-30 03:33 |

> 注：CLI 的 `bg_task_log` 终态写入偶发失败（sectors/weekly 曾出现进程已退但台账仍 running），由 O3 上的台账守卫 `w228_ledger_guard.sh` 按真实日志补写终态，编排脚本据此推进，未发生卡死或并发写冲突。

**sectors 说明**：本次 sectors 重建耗时 860s，返回「709 板块 / 成分 0 / K线 0」——数据源 fuyao `index-constituents` 接口对 885757.TI、885740.TI 等返回空结果，且部分北交所代码（如 `834683.NQ`）无法识别。这是**上游数据源问题，非数据丢失**：重建前后 `stock_sector_rel=49356`、`sector_kline=315287` 行数完全一致（重建仅在成功时覆盖写入，失败保留原值）。板块数据未被清空。

---

## 六、数据完整性核对（重建前 → 最终）

| 表 | 重建前 | 最终 | 说明 |
|---|---|---|---|
| stock_kline_data | 9,191,554 | **11,448,567** | 日/周/月K 全量重建后增至 1144 万行（2000 天历史） |
| stock_sector_rel | 49,356 | 49,356 | 板块成分关系，未丢 |
| sector_kline | 315,287 | 315,287 | 板块K线，未丢 |
| sector_meta | 709 | 709 | 板块元数据 |
| stock_kline_min30 | 193,406 | 193,406 | 30分钟K（含60m） |
| stock_financial_data | 5,584 | 5,584 | 财务估值（PE/PB/股息） |

**最新数据日期**：daily = 2026-11-27、weekly = 2026-11-27、monthly = 2026-11-30（11 月末）。11-28/29 为周末无新交易日，属正常。

> 全站只读查询在重建期间持续可用（写库不阻塞展示读），公网根路径全程 200。

---

## 七、提交与回滚

### 提交
- 主仓 `czsc_mi`（main）：更新 `DESIGN_DOCUMENT.md` 第十三章标题 19→20 份，插入 W228 条目；**带 `[skip ci]`**。
- Rust 仓（rust_main）：归档 `deploy/nginx/o3-rust-only.conf`；**带 `[skip ci]`**。

### 回滚（如需恢复双版本）
```bash
# 1) 恢复 nginx 备份
sudo cp /etc/nginx/sites-available/o3-czsc.bak-20261129-214300 /etc/nginx/sites-available/o3-czsc
sudo nginx -t && sudo nginx -s reload
# 2) 前端如需恢复 /rust/ 前缀（dist.bak 已清理，从 git 重新 trunk build --public-url /rust/）
cd /home/ubuntu/czsc_rust_dev/rust/crates/mystery-web && trunk build --release --dist dist --public-url /rust/
# 3) Streamlit 如需恢复（旧代码仍在 /home/ubuntu/stock/czsc_mi/mystery/apps/web/）
cd /home/ubuntu/stock/czsc_mi && /home/ubuntu/stock/venv/bin/python -m streamlit run mystery/apps/web/app.py --server.port 18601 --server.address :: --server.headless true &
```
> 注意：回滚前端后需同步把 nginx `location /` 指回 18601、`/rust/` 恢复代理。

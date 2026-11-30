# W200 全栈 Rust 重构 M3b —— 只读展示迁移交付说明

## 一、结论

M3b 已在 O3 隔离工作区完成并推送 GitHub `rust_main`（commit `8edf4b0`，`56b6620..8edf4b0`）。
在 M3 第一步「只读真实数据看板」基础上，把 Python Streamlit 的**四类只读展示 view**（扫描结果 / 板块 / 自选 / 个股详情）迁到 Rust 后端 API + Leptos WASM 前端。
本地 / O3 / 远端三处 HEAD 一致、工作区干净。

> 重要：本步仍是**只读、隔离验证**里程碑，**未切流、未下线 Streamlit**（原因见第五节）。

## 二、做了什么

### 后端 `mystery-server`（零新增依赖）

复用 M3 的 SQL-over-HTTP 通道（`std::net::TcpStream` 手写 HTTP），指向真实主库 `/home/ubuntu/stock/data/db/mystery_cache.db`。

- `data.rs` 新增只读查询方法：`scan_jobs` / `scan_results`（信号过滤 + 最低分 + 限量）/ `scan_payload` / `sectors` / `sector_stats` / `sector_bars` / `sector_stocks` / `watch_rules` / `watch_conditions` / `watch_targets` / `stock_financial` / `stock_industry` / `stock_sectors` / `macd_states`；`RowSet::as_items` 行转 JSON（自动还原 `json_extract` 的对象/数组文本）。
- **代码格式归一**（对齐 Python 两套口径）：
  - 板块 K 线与 meta：`ths_885863` / `885863.TI` → `ths_885863`；
  - 板块成分股：`ths_885863` / `885863.TI` → `885863.TI`；
  - 个股代码：`600519.SH` → `sh.600519`，已是库内格式 `sh.600519` 时原样返回。
- `main.rs` 注册 11 个只读 API，统一 `guard_sql` 保护：

| API | 用途 |
|---|---|
| `/api/scan/jobs?n=20` | 扫描任务列表 |
| `/api/scan/results?job_id=&signal=&min_score=&n=` | 结果（signal=true_resonance/vap_atr/chip_low） |
| `/api/scan/payload?job_id=&symbol=` | 单条完整 payload |
| `/api/sectors` | 板块清单 |
| `/api/sector/stats?code=` | 成分股数 + 板块K线最新日期 |
| `/api/sector/bars?code=&n=` | 板块K线 |
| `/api/sector/stocks?code=` | 板块成分股 |
| `/api/sector/analysis?code=&n=` | 板块实时分析（复用 core） |
| `/api/watch/rules` | 自选规则列表 |
| `/api/watch/detail?id=` | 规则条件 + 标的 |
| `/api/stock/detail?code=` | 个股财务 + 行业 + 板块 + 分钟MACD |

### 前端 `mystery-web`（Leptos 0.8 CSR / WASM）

- 顶部 5 个 Tab：大盘指数 / 扫描结果 / 板块 / 自选 / 个股详情。
- 扫描：任务 chip + 信号过滤 chip + 评分降序表（代码/名称/评分/建议/阶段/换手/价/三振/VAP/低位）。
- 板块：清单点击 → 成分股 + 复用 M2 core 的实时分析（均线/MACD/平台/阶段）。
- 自选：规则表 → 条件明细 + 标的表。
- 个股详情：代码查询 → 财务 PE/PB/ROE + 行业 + 所属板块 + 30m/60m MACD 状态。
- wasm 561K，`trunk build --release` 通过。

## 三、端到端验证（O3 真实主库）

| 验证项 | 结果 |
|---|---|
| `/api/scan/jobs` | job#6 全市场扫描 5589 ok / 6 fail，trade_date 2026-11-27 |
| `/api/scan/results?job_id=6` | 移远通信 65.8、瑞晨环保 58.0 等真实评分/建议 |
| `/api/scan/results?signal=true_resonance` | 真三振筛出中国移动（600941.SH） |
| `/api/sectors` | 709 个板块（含 ths_/TI 两种 code） |
| `/api/sector/stats?code=ths_885863` | 磷化工 67 只成分股，最新K线 2026-11-27 |
| `/api/sector/stocks`（两种格式） | ths_885863 / 881101.TI 均正确返回成分股 |
| `/api/sector/analysis?code=ths_885863` | MA/MACD/平台/阶段完整（复用 core） |
| `/api/watch/rules` | 3 条规则（含命中次数/条件数/标的数） |
| `/api/stock/detail?code=600941.SH` | PE 17.89 / PB 1.64 / 中国移动 / 通信服务+电信运营商 |
| 首页 / wasm / js | 200 / 561905 B / 30882 B |
| `cargo test --workspace --release` | 全绿（core 金标对拍 5+1+1 测试） |
| 现有 Streamlit Web | HTTPS 200，未停服 |

验证服务均已停止，端口 18610/18620 无残留。

## 四、技术取舍

- **只读、不写库**：本步所有 API 只读，不触发扫描/同步/通知，风险可控。
- **零新增依赖**：延续 SQL-over-HTTP + TcpStream，不引入 rusqlite/reqwest（O3 aarch64 离线缓存缺相关 crate）。
- **口径对齐**：扫描精简字段、板块代码归一、个股代码转换均逐项对照 Python 侧实现，避免语义漂移。
- **core 复用**：板块实时分析直接复用 M2a/M2b/M2c 已迁移的 `mystery-core`，保证与个股分析同一套算法。

## 五、为什么暂不切流下线 Streamlit

M3 完整定义是「迁 services（扫描/同步/日报）+ Web 全功能，Web 在 O2 部署切流，下线 Streamlit」。
当前完成的是**全部只读展示 view + 指数/板块分析**，仍有写操作与后台任务未迁移。建议后续：

1. **M3c**：迁写操作与后台任务（扫描启动/同步/定时任务/通知）到 Rust。
2. **M3d**：O2 灰度切流（独立端口/域名 + nginx 权重切换，保留 Streamlit 秒级回滚），全功能验收后再下线。

## 六、常用命令

```bash
# O3 隔离验证
systemd-run --user --unit=m3b-sql-test --collect \
  --setenv=MYSTERY_DB_PATH=/home/ubuntu/stock/data/db/mystery_cache.db \
  --setenv=MYSTERY_SQL_PORT=18610 /home/ubuntu/stock/czsc_mi/scripts/sql_server.py
systemd-run --user --unit=m3b-rust-test --collect \
  --setenv=MYSTERY_RUST_PORT=18620 \
  --setenv=MYSTERY_WEB_DIR=/home/ubuntu/czsc_rust_dev/rust/crates/mystery-web/dist \
  --setenv=MYSTERY_SQL_ENABLED=1 --setenv=MYSTERY_SQL_URL=http://127.0.0.1:18610/sql \
  /home/ubuntu/czsc_rust_dev/rust/target/release/mystery-server
curl -s "http://127.0.0.1:18620/api/scan/results?job_id=6&n=5"
systemctl --user stop m3b-rust-test.service m3b-sql-test.service

# 提交推送
cd /home/ubuntu/czsc_rust_dev && git add -A && git commit -m "..." && git push origin rust_main
```

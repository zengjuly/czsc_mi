# W163 ALT 大盘指数与板块日期陈旧——修复交付说明

## 问题
ALT 页面上「各大指数研判」数据日期停在 **2026-11-17**、「行业板块研判」停在 **2026-11-20**（当前 11-25），而个股日线已到 11-24。用户反馈"日期还是不对"。

## 根因（两层）

### 1. 数据层：ALT 缺 fuyao API key（主因）
- ALT 的 `/opt/stock/.stockrc` 里 `HITHINK_FINANCE_API_KEY` 是**空值**，而 O2/zz 都配了正确 key。
- 指数走 `fetch_index` → fuyao `index-historical`，板块走 `sector-sync-kline` → 同源 fuyao 接口；无 key 时在线取数直接返回空，数据长期不再更新。
- 实测：补 key 前 `get_index_daily` 返回 EMPTY，库里指数停在 11-17、板块停在 11-20。
- 这是 ALT 装机时 installation 脚本的 key 同步步骤未生效（`.env` 里有正确 key，但 `.stockrc` canonical 变量留空）。

### 2. 展示层：报告详情页优先用旧 job 快照
- `_render_market_overview` 里指数优先取 job 落库的 `index_analysis` 快照。job 129 是凌晨（无 key 时）扫的，快照日期 11-17。
- 即便事后修好数据源、库更新到 11-24，详情页仍显示旧快照 → 日期恒旧。

## 修复

### 数据修复（ALT）
1. `.stockrc` 填入正确 key（与本机 `Financial-API/.env` 一致，已备份 `.stockrc.bak.w163`）。
2. 刷新 8 只宽基指数（000001.SH 等）：`fetch_index` 在线命中 `ths_official` 并回写库，全部到 **11-24**。
3. 跑 `czsc-mi sector-sync-kline --days 15`：688 个板块中 687 个更新（1 个 `ths_886109` 空返回），写入 8931 行，板块全部到 **11-24**。

### 代码修复（三机共性，commit `bde1a76`）
- 新增纯函数模块 `mystery/apps/web/market_freshness.py`：`fresh_indexes(snapshot, live)` —— 快照最大日期落后于实时数据时回退实时，正常情况尊重 job 快照。
- `scan.py` 的 `_render_market_overview` 改用该函数，报告详情指数日期不再陈旧。
- 新增单测 `tests/test_w163_index_snapshot_freshness.py`（6 项，覆盖快照旧/新/无日期/空/混合）。

## 验证
- 三机文件 md5 一致；W163 + W92 测试全绿（zz 15 项、O2/ALT 各 6 项）。
- **ALT 真实库端到端**：旧 job 快照指数 11-17 → 实时 11-24 → 页面最终 **11-24**；板块页面 **11-24**。
- 三机 Web 已清缓存重启，HTTP 均 200（ALT 18601/25825、O2 18602、zz 18601）。
- GitHub 代码已推送到 `bde1a76`（显式 token URL 推送，规避 remote PAT URL 写法超时）。

## 持久性确认
- ALT 定时调度（supervisor）与 `daily_pipeline.sh` 都 source `.stockrc`（含新 key），不再覆盖。
- `daily_report.sh` 有从 config.yaml 覆盖 key 的风险，但它不在定时链路内；`.env` 里 key 也正确，双保险。

## 请用户确认
强刷 ALT 页面（Ctrl+F5）：「各大指数研判」「行业板块研判」的日期应均为 **2026-11-24**。

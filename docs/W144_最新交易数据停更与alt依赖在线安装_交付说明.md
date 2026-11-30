# W144 最新交易数据停在 11-20 修复 + alt 依赖在线安装

## 一、用户反馈的两个问题

1. **alt 分析数据停在 11-20**（当前 11-23/24，11-21/22 是周末）
2. **alt 为什么没有安装完全的依赖** —— 明确要求：**stock-web 用在线安装，不用 rsync**

两个问题都已解决。

---

## 二、问题2：alt 缺 stock-web 的根因与在线安装

### 根因
`stock-web`（通达信在线行情服务，提供 8080 `/api/quote`/`/api/kline`）此前靠从 O2 **rsync 传 12MB 二进制**到 alt。O2 上的 `alt_transfer.log` 显示 11-23 连续 4 次：
```
rsync error: error in rsync protocol data stream (code 12)
```
传输始终失败 → alt 一直缺 stock-web、无 8080 端口 → 分钟数据/实时行情/日线增量都拿不到最新。

### 在线安装（已全部在线完成，零 rsync）
| 步骤 | 操作 | 结果 |
|---|---|---|
| 1 | 阿里云镜像下载 Go 1.22.5（66MB）到 `/opt/go` | ✅ `go1.22.5 linux/amd64` |
| 2 | `gh-proxy` 在线 clone `oficcejo/tdx-api` 源码到 `/opt/stock/tdx-api-src` | ✅ 含 `web/server.go` |
| 3 | `go mod tidy` + `go build -ldflags="-s -w"` 编译出 `stock-web` | ✅ `BUILD_OK`，12.69MB |
| 4 | 复制 `static/` 静态文件到 `/opt/stock/tdx-api/static/` | ✅ |
| 5 | 写 cron 守护 `/usr/local/bin/tdx-web-guard.sh`（带启动锁），crontab 每分钟检查 | ✅ |
| 6 | 启动 stock-web，等待首次初始化（约 3.5 分钟加载 52964 只代码） | ✅ 8080 监听 |
| 7 | 在线装 pip（ensurepip）+ 升级 duckdb 1.5.6→2.0.0 | ✅（见下文）|

验证：
```
/api/quote?code=000001 → {"code":0,...,"K":{"Close":12340},"ServerTime":"..."}
/api/kline?code=000001&period=day → 8537 根，最后一根 2026-11-23
```

> 说明：alt 是 proot 容器、无 systemd，故用 cron 守护而非 systemd 服务；`alt-supervisor.sh` 未改动，零干扰。

---

## 三、问题1：数据停在 11-20 的完整因果链与修复

诊断发现这是**多因素叠加**，O2（真相源）和 alt 都中招，并非 alt 单独故障：

```
akshare 1.20.45+ 删除 tool_trade_date_hist_sina
  → 交易日历获取失败，回退 DB max date (11-20)
  → get_latest_trade_date() 误判"最新交易日=11-20"
  → sync 的新鲜度通道认为所有票都已最新，全部跳过（synced=5224 但 rows=0）
  → SQLite 日线永远停在 11-20
同时：
  marketdb auto-sync 的 cron 用相对路径 ./data/market.duckdb
  → cron 工作目录不对，连到空库（_meta missing）一直失败
  → DuckDB 停留 11-20，presync 也无增量可灌
```

### 修复清单（均已落地）

| # | 修复 | 位置 | 验证 |
|---|---|---|---|
| 1 | `calendar.py` 优先用新 API `calendar_trade_date_hist_sina`，旧名兜底 | 四机 `mystery/adapters/calendar.py`（md5 `ffe859...` 全一致）| `get_latest_trade_date()` 从 11-20 → **11-23** |
| 2 | `marketdb auto-sync` cron 改绝对路径 + 显式 `cd Financial-API`（source .env 后再 export 覆盖）| O2、alt 的 crontab | 手动跑 `mode=incremental local_max=11-20 → applied 11-23 parquet` |
| 3 | alt duckdb 升级 1.5.6 → 2.0.0（在线 pip）| alt `/opt/venv` | 能读 market.duckdb（旧版报 version 69 错误）|
| 4 | alt 在线安装 stock-web + cron 守护 | alt | 8080 /api/quote、/api/kline 正常，含 11-23 数据 |

> git 提交：`d79194d`（W144 calendar API 更名修复）已推送 origin/main。四机 calendar.py md5 一致。

### 数据更新结果（最终验证）

| 项 | 修复前 | 修复后 |
|---|---|---|
| O2 DuckDB `v_daily_qfq` MAX | 11-20 | **11-23**（5570 行）|
| O2 SQLite `stock_kline_data` MAX | 11-20 | **11-23**（5213 行）|
| alt DuckDB MAX | 11-20 | **11-23** |
| alt SQLite MAX | 11-20 | **11-23**（5213 行）|
| alt `/api/kline` 最后一根 | 11-20 | **11-23** |
| O2 Web / alt Web | — | 302（鉴权正常）/ 200 |

> 11-21（周六）、11-22（周日）无交易，DuckDB 中这两天 0 行，符合预期。

---

## 四、注意 / 遗留

- **alt 本地 marketdb 工具**依赖声明 `duckdb<2`，升级到 2.0.0 后有 pip 依赖警告；但 alt 的 SQLite 数据实际是靠 stock-web 8080 + presync 灌入，marketdb CLI 仅用于更新 DuckDB，已验证可用。若后续 marketdb CLI 出现兼容问题，可回退到 1.5.x 并用 O2 传 parquet 的方式，但当前无需处理。
- **O1** 走远端 API 模式（读 O2 数据），O2 数据已更新，O1 无需单独同步。
- **stock-web 首次初始化慢**（约 3.5 分钟加载 5.3 万代码）属正常，守护脚本带 5 分钟启动锁避免重复拉起。
- **gcloud 节点超时**（上一任务）：根因是 GCP 防火墙未放行 8443，等用户放行；已明确**不在 vless 上用 frp**。本次未触碰。

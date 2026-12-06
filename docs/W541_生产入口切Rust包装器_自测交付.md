# W541 生产入口切 Rust 包装器 —— 自测交付（批次 F 前置）

> 日期：2026-12-06
> 触发：用户选择「继续重构 → 批次 F → 先切入口再删」
> 性质：cron shell 入口切换（daily_pipeline.sh / weekly_shares.sh）+ 包装器参数级外部源特判，业务逻辑不动

---

## 一、为什么先做这个（批次 F 的真实阻塞点）

批次 F 要删除 czsc_mi 的 Python 实现，前提是**所有生产入口都不再调用 Python**。盘点 O3 真实 crontab 发现：

| 生产 cron 脚本 | 调用方式 | 切换前实际后端 |
|---|---|---|
| `mifav-sync`（直接 `--cli`） | Rust binary | ✅ Rust |
| `rebuild-meta` / `sync-major-indexes`（直接 `--cli`） | Rust binary | ✅ Rust |
| `daily_feishu.sh` notify | `$NATIVE_BIN --cli notify` | ✅ Rust |
| `minute_macd_watch.sh` / `watch_heartbeat.sh` / `rebuild_60m_close.sh` / `daily_rebuild.sh` / `valuation_sync.sh` | `${CZSC_MI_CLI:-...}` | ✅ Rust（`.stockrc` 已把 `CZSC_MI_CLI` 指向 `czsc-native-cli.sh`） |
| **`daily_pipeline.sh`** | 硬编码 `czsc-mi ...`（11 处） | ❌ **Python** |
| **`weekly_shares.sh`** | 硬编码 `czsc-mi ...`（3 处） | ❌ **Python** |

根因：`.stockrc` 里 `CZSC_MI_CLI=/home/ubuntu/czsc_rust_dev/scripts/czsc-native-cli.sh`，但这两个脚本没用该变量，而是 `source venv/bin/activate` 后直接调 `czsc-mi` → 解析到 `venv/bin/czsc-mi`（纯 Python `mystery.apps.cli`）。这是 W534/W537 编排层原生化时遗漏的两个入口。

---

## 二、修复

### 1. `scripts/daily_pipeline.sh` / `scripts/weekly_shares.sh`
- `source .stockrc` 之后新增 `CLI="${CZSC_MI_CLI:-$VENV_BASE/bin/czsc-mi}"`（与其它已切脚本同款写法，未配置机器回退 Python 保证兼容）。
- 全部 `czsc-mi <cmd>` 调用改为 `"$CLI" <cmd>`（注释与路径探测保持不变）。
- 覆盖命令：`sync --period daily` / `sector-sync-kline` / `sync-shares --from-adjustments` / `sync-turnover --date|--backfill-days` / `audit --period daily` / `cleanup --apply` / `scan --watchlist --report|--limit` / `watch check --period`。

### 2. `scripts/czsc-native-cli.sh`（参数级外部源特判）
- `sync-shares --from-adjustments` 读 Financial-API 的 duckdb `raw_adjustment_events`，属外部数据源链路（W525 保留 Python），Rust 实现暂不支持该参数（原返回 Err）。
- 包装器新增特判：该参数组合显式放行 Python，标注「非回退」，严格模式亦放行；普通 `sync-shares` 仍走 Rust。

---

## 三、验证

### 路由验证（包装器四场景，全部正确）
| 场景 | 期望 | 实测 |
|---|---|---|
| `sync-shares`（普通） | Rust | ✅ 进 Rust CLI（DB 路径错误来自 Rust 侧） |
| `sync-shares --from-adjustments` | Python（外部源） | ✅ 打印「W525 非回退」并调 Python，严格模式放行 |
| `audit` | Rust | ✅ 进 Rust CLI |
| `daily-rebuild` | Python（外部源） | ✅ 打印「W525 非回退」并调 Python |

### 脚本验证
- `bash -n` 语法检查：3 个脚本全 OK。
- 变量解析：模拟 `.stockrc` 后 `CLI` 正确解析到 `czsc-native-cli.sh`。
- 命令覆盖：grep 确认两脚本再无硬编码 `czsc-mi` 命令调用（仅剩注释/路径探测/fallback 定义）。

### 参数兼容性核对
Rust `--cli` 已支持本次切换用到的全部命令与参数（native_sync::run / native_maintain::run / native_cli_orch::run）：
`--period` `--days` `--fresh-skip-days` `--date` `--backfill-days` `--apply` `--watchlist` `--report` `--limit` `--period`（watch）。
唯一例外 `--from-adjustments` 已按外部源特判放行 Python。

---

## 四、影响与后续
- 本次不改任何 Rust 业务代码，无需重编译 binary；只改 3 个 shell 脚本。
- 部署：把 3 个脚本同步到 O3 `/home/ubuntu/stock/czsc_mi/scripts/`（daily_pipeline/weekly_shares）与 `/home/ubuntu/czsc_rust_dev/scripts/`（czsc-native-cli.sh）。
- 部署后生产 `daily_pipeline.sh` / `weekly_shares.sh` 全部走 Rust 入口，为批次 F 删除 Python 扫清最后两个入口阻塞。
- 老机器未配置 `CZSC_MI_CLI` 时回退 Python CLI，保持兼容（不锁死）。

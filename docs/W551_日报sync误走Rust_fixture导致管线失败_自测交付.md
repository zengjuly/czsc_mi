# W551 · 日报 sync 误走 Rust fixture 导致管线失败 · 自测交付

> 日期：2026-12-07 18:00 生产告警 → 当日修复

## 一、现象

O3 18:00 日报：

```
[daily_pipeline] 1/5 同步行情（日线最近 30 天，W116 快速通道单次增量）...
[cli] sync 需要 --bars-json <file>
[daily_feishu] pipeline 返回码: 1
```

管线在第 1 步直接退出，后续板块 / 换手 / 扫描 / 日报均未执行。

## 二、根因

W541 把 `daily_pipeline.sh` 的 `czsc-mi sync --period daily --days 30` 切到统一 Rust 包装器 `czsc-native-cli.sh`，而包装器把 `sync` 列入 `NATIVE_CMDS` → Rust `--cli sync`。

但 Rust 侧 `native_sync::run_sync_market()`（W531）只实现了**对拍 fixture 模式**：

```rust
let bars_json = arg(args, "--bars-json").ok_or("sync 需要 --bars-json <file>")?;
```

它没有生产在线取数（tdx-api / duckdb）能力，一进生产就因缺 `--bars-json` 返回 Err。属于 W541 白名单划错，不是数据缺失，也不是 tdx-api 故障。

## 三、修复

按 W525 边界（外部数据源保留 Python），把 `sync` 从 `NATIVE_CMDS` 移到 `EXTERNAL_CMDS`：

- `scripts/czsc-native-cli.sh`（O3 生产在用）
- `rust/scripts/czsc-native-cli.sh`（另一份历史副本，同步修正）

```diff
-NATIVE_CMDS="sync sync-major-indexes ..."
+NATIVE_CMDS="sync-major-indexes ..."
-EXTERNAL_CMDS="daily-rebuild valuation-sync"
+EXTERNAL_CMDS="sync daily-rebuild valuation-sync"
```

生产 `sync` 重新走 Python CLI；Rust fixture 对拍不受影响，仍可直接 `mystery-server --cli sync --bars-json ...` 调用。严格模式 `MYSTERY_NATIVE_FALLBACK=0` 对外部源命令放行。

未改 Rust 业务代码、未改 `daily_pipeline.sh`、无需重编译二进制。

## 四、自测

| 场景 | 期望 | 实测 |
|---|---|---|
| `sync --period daily --days 30` | Python | ✅ `PY: sync ...` |
| `sync --period daily --days 30`（严格模式） | Python | ✅ `PY: sync ...` |
| `scan --watchlist --report` | Rust | ✅ `RUST: --cli scan ...` |
| `audit --period daily` | Rust | ✅ `RUST: --cli audit ...` |
| `sync-shares --from-adjustments` | Python（W541 既有特判） | ✅ 未回归 |
| `daily-rebuild` | Python（既有外部源） | ✅ 未回归 |
| `bash -n` 两个脚本 | OK | ✅ |

## 五、部署

1. 本地 commit → 一次 push 到 GitHub `main`。
2. O3：`git fetch origin main && git reset --hard FETCH_HEAD`，同步两个包装器脚本。
3. 手动重跑 `daily_pipeline.sh` 验证 5 步全绿（含飞书日报），并核对当天行情已更新。

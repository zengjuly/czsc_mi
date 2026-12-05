# W534 批次 E：日报通知 Rust 化 + cron 入口切换 自测交付

## 一、范围与边界

按 W525 蓝图与用户确认边界：**外部数据源服务本体不切 Rust**（Financial-API / duckdb / marketdb / Fuyao / tdx-api 保留 Python）；**czsc_mi 仓库内取数编排 → 写库 → 日报通知 → cron 调用全部切 Rust**。

本批完成：
1. `scripts/feishu_notify.py`（235 行）→ `native_notify.rs`，注册 `mystery-server --cli notify`
2. cron 编排入口切换：`czsc-mi <cmd>` → `mystery-server --cli <cmd>`（已覆盖子命令）
3. crontab 3 处直接 Python 调用切 Rust 原生入口；`marketdb auto-sync`（外部源）保留不动

## 二、实现要点

### native_notify.rs（~430 行）

- **DB 读取**：rusqlite 直连 `MYSTERY_DB_PATH`，scan_jobs 优先"当日 watchlist"→ fallback 最新（W41），Top8 + 真三振按 score desc
- **score 格式**：对齐 Python `str(float)`（整数值带 `.0`，如 `65.0`），避免 Rust 默认 `65`
- **大盘滤网**：复刻 `core/market_env.py` 纯函数——双锚 sh.000001 / sz.399311 各 250 根 daily，`anchor_env`（站年线/多头排列/20日涨幅）+ `market_env`（四档 verdict）+ `market_env_line` 一行摘要；读库计算，零在线源依赖
- **报告链接**：`detail_url` 复用 `auth::make_auth_token()`（已与 Python HMAC token 互通）；Excel 静态直链按 UTF-8 percent-encode（对齐 `urllib.parse.quote(safe='')`）
- **管线状态**：当日 `pipeline_status.json` 三段状态（板块K线/股本/换手），全部 ok 或 DEGRADED 降级提示
- **webhook 渠道**：FEISHU_WEBHOOK_SCAN > ~/.config/.../feishu_webhook_scan > 通用 env/文件；未配置打印预览 exit 0，curl 发送失败 exit 1（W41 语义）
- **--error 告警分支**：`❌ Mistery 日报任务失败（时间）\n{错误前1500字}`
- **对拍调试入口**：`--dump-text`（只输出文本不发送）、`--auth-token`（注入固定 token）、`--market-env-json`（注入大盘滤网）——生产省略这些参数走真实逻辑

### auth.rs

新增 `pub fn make_auth_token()` 包装（凭据缺失返回空串），供 native_notify 复用，与 Python token 互通。

### cron 切换（可回滚）

- **统一包装器** `/home/ubuntu/czsc_rust_dev/scripts/czsc-native-cli.sh`：`czsc-mi <cmd>` → `mystery-server --cli <cmd>`；白名单命令走 Rust，未覆盖命令回退 Python，`MYSTERY_NATIVE_FALLBACK=0` 严格模式直接报错
- **`.stockrc`** 追加 `export CZSC_MI_CLI=<包装器>`（各 shell 已支持该环境变量覆盖，脚本内容零改动）
- **`daily_feishu.sh`** 两处 `python scripts/feishu_notify.py` → `$NATIVE_BIN --cli notify`（含 `--error` 分支）
- **crontab** 3 处替换：`czsc-mi mifav-sync` → `--cli mifav-sync`；`rebuild_meta_from_marketdb.py` → `--cli rebuild-meta`；`sync_major_indexes.py` → `--cli sync-major-indexes --force`
- **新增外部源适配** `scripts/export_dim_symbol.py`：Rust rebuild-meta 生产模式读 duckdb dim_symbol 的桥接（数据源保留 Python，符合边界）
- **备份**：`.stockrc.bak-W534-20261205-144635`、`daily_feishu.sh.bak-W534-*`、`crontab.bak-W534-20261205-145127`

## 三、对拍验证（隔离 fixture，未碰生产写库）

| 场景 | Python | Rust | 结果 |
|---|---|---|---|
| 日报消息（Top8/真三振/大盘滤网/管线状态/报告链接） | `_build_ok_message()` | `--cli notify --dump-text` | **逐字符一致** |
| score 显示（65.0 / 88.5 / 11.0） | str(float) | `py_float_str()` | 一致 |
| 失败告警 `--error` | 结构 | `--dump-text` | 结构一致（时间行动态） |
| 单元测试 | — | — | **112 passed**（104 → 112） |

fixture：确定性 scan_jobs（当日 watchlist 优先于 market）+ 8 条 scan_results（2 真三振）+ 双锚各 260 根日线 + pipeline_status + 固定 auth token。

## 四、cron 入口覆盖盘点

| 子命令 | Rust --cli | 本批切换 |
|---|---|---|
| sync / sector-sync-kline / sync-shares / sync-turnover / audit / cleanup / rebuild-meta / sync-major-indexes | ✅ | ✅ 经包装器 |
| minute-macd run / rebuild / rebuild-60m | ✅ | ✅ 经包装器 |
| mifav-sync / rebuild | ✅ | ✅ crontab / 包装器 |
| **notify（日报）** | ✅ 新增 | ✅ daily_feishu.sh 直切 |
| scan / watch check / daily / daily-rebuild / valuation-sync | ❌ 编排层仍在 Python | ⏸ 包装器临时回退 Python（E-2 补 Rust 编排入口后切换） |

## 五、灰度与回滚

- `marketdb auto-sync` 外部源未动；未覆盖子命令经包装器回退 Python，生产不中断
- 回滚：恢复 `.stockrc.bak-W534-*` / `daily_feishu.sh.bak-W534-*` / `crontab.bak-W534-*` 三份备份即可
- 严格模式 `MYSTERY_NATIVE_FALLBACK=0` 可验证哪些命令仍未覆盖（未覆盖直接 exit 2）

## 六、提交与推送

本地 feat + docs 两个 commit，一次性 push 到 `origin/main`（不 squash、不改历史）。

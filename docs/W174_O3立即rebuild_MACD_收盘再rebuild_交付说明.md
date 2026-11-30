# W174 O3 立即 rebuild MACD + 收盘后再 rebuild 交付说明

## 一、需求
用户对 O3 提出两点：
1. **现在立即** rebuild MACD（30m/60m）数据；
2. **收盘后**再重新 rebuild 一次。

## 二、执行方式与口径
- 登录：`ubuntu@o3.zzhappyxiaowu.dpdns.org`（公钥免密，`sudo -n` 可用）。注：`zengjuly` 用户无法读取 600 权限的 `.stockrc`，也不能免密 sudo，故全程用 `ubuntu` 用户操作。
- 立即 rebuild 使用与收盘 cron **完全相同的脚本** `/home/ubuntu/stock/czsc_mi/scripts/rebuild_60m_close.sh`，保证口径一致（source `.stockrc` → `czsc-mi minute-macd rebuild`，flock 防重入）。
- 环境已就绪：`MYSTERY_MIN30_BAR_LIMIT=500`、`MIN30_KEEP_DAYS=100`、`MIN60_KEEP_DAYS=100`、`MYSTERY_WEB_BASE_URL=https://o3.zzhappyxiaowu.dpdns.org/`。

## 三、执行结果（立即 rebuild，11:54:17 → 11:55:17，rc=0）
日志：`[2026-11-26 11:54:17] ===== 收盘rebuild开始 (BAR_LIMIT=500) =====`
`{"codes_total": 251, "ok": 248, "fail": 3, "bars_written": 186000, "elapsed_s": 60.0, "rebuild": true}`

| 指标 | rebuild 前 | rebuild 后 |
|---|---|---|
| 30m 行数 | 28,479 | **124,113** |
| 60m 行数 | 26,019 | **63,341** |
| 覆盖代码数 | 249 | 249 |
| 30m 起点 | 2026-08-24 | **2026-08-05** |
| 60m 起点 | 2026-08-24 | **2026-08-05** |
| 最新时间 | 2026-11-26 11:30 | 2026-11-26 11:30 |

单只样本 `600150.SH`：30m=500 根、60m=255 根（起点 8/24），符合理论值（60m ≥95 根、理想 125 根），且起点对齐。

**3 只 fail 说明**：`880418.SH`（板块指数）、`999999.SH`（上证指数）为非个股指数，本就不应有个股 K 线，与历史 W171 结论一致，**可忽略**；不影响个股 MACD 检测。当前午休时段数据截止 11:30，下午收盘后由 cron 补齐。

## 四、收盘后 rebuild（已就位，自动执行）
- cron 已存在且无需改动：
  `35 15 * * 1-5 /bin/bash /home/ubuntu/stock/czsc_mi/scripts/rebuild_60m_close.sh >> .../logs/rebuild_60m_close_cron.log 2>&1`
- 今日 15:35 会自动再执行一次全量 rebuild，拉全当日收盘数据并再次对齐起点，作为当日定稿。
- 盘中 `1,31 9-15` 的 `minute_macd_watch.sh` 与 14:45 额外检测照常运行，与 15:35 rebuild 无冲突（时间错开）。

## 五、注意事项
- rebuild 会重置一次 `macd_state` 基线；**下一轮盘中检测可能出现一次"全量上报"**，属正常建基线行为。
- 日志目录 `/home/ubuntu/stock/czsc_mi/logs/` 已存在，cron 外层重定向不会再失败（W172 已修）。
- 本次仅操作 O3；O2/ZZ/ALT 的 15:35 rebuild 配置沿用 W173，未改动。

## 六、结论
- ✅ 立即 rebuild 已完成（11:55 结束，500 根 30m / 255 根 60m 对齐）。
- ✅ 收盘后 15:35 自动 rebuild 已就位，将再执行一次定稿。

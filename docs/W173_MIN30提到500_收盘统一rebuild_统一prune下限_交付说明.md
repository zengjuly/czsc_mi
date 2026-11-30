# W173 BAR_LIMIT→500 + 收盘统一 rebuild + 统一 prune 下限 交付说明

## 一、需求与背景
承接 W172 三机 MACD 报告不一致问题。理论分析结论：MACD(12,26,9) 的 60m K 线需 ≥95 根（0.1% 精度）、理想 125 根（0.01%）；且必须起点对齐。用户要求：
1. `MYSTERY_MIN30_BAR_LIMIT` 从 200 提到 **500**；
2. 收盘后统一 rebuild（对齐起点、避开盘中半成品 bar）；
3. 统一 prune 保留下限。

## 二、关键约束（诊断发现）
- **prune 按天数裁剪**：`MYSTERY_MIN30_KEEP_DAYS` 默认 20 天、`MYSTERY_MIN60_KEEP_DAYS` 默认 40 天，五机均未显式配置。只改 BAR_LIMIT 不改 prune → 拉回的 500 根会被立即裁掉。
- 实测 API：`limit=500` 返回 500 根 30m（2026-08-24 ~ 11-26，约 94 自然日），聚合出 250 根 60m。**94 天 > 默认 40 天**，故 prune 下限必须设 ≥100 天。
- 500 根 30m → 250 根 60m，理论上遗留影响 <0.01%，落在"跨系统一致"档。

## 三、执行内容（四台：O3 / O2 / ZZ / ALT；O1 未跑 MACD，跳过）
### 1. 配置持久化（各机 .stockrc）
```
export MYSTERY_MIN30_BAR_LIMIT=500
export MYSTERY_MIN30_KEEP_DAYS=100
export MYSTERY_MIN60_KEEP_DAYS=100
```
各机原文件已备份为 `.stockrc.bak.w173`。环境变量生效已验证（`_BAR_LIMIT=500, MIN30_KEEP_DAYS=100, MIN60_KEEP_DAYS=100`）。

### 2. 单只实测验证（O3，600150.SH）
- 拉回 30m=500、聚合 60m=250；
- 写入后 30m=500、60m=255；
- 全局 prune 裁掉 **0 根**（100 天下限 > 94 天覆盖）→ 500 根完整保留。✅

### 3. 收盘统一 rebuild 脚本
新增 `scripts/rebuild_60m_close.sh`（四台均已分发、chmod +x）：
- 路径/CFG/VENV 全部自动探测（兼容 O3/O2/ZZ/ALT 不同布局，ALT 走 `/opt/venv`、`/opt/stock/.stockrc`）；
- flock 防重入、周末跳过、日志写 `$BASE/logs/rebuild_60m_close.log`；
- 执行 `czsc-mi minute-macd rebuild`（500 根全量重拉覆盖），保证起点对齐。
- **cron：`35 15 * * 1-5`**（收盘 15:00 后 35 分钟，tdx-web 已定稿，避开半成品）。

### 4. 配置同步到 GitHub（mi_fav.git）
| 实例 | 目标文件 | 提交 |
|---|---|---|
| O3 | `o3/stockrc.env` + `o3/crontab.txt` | fbaa04d |
| O2 | `env/.stockrc.o2` | 0f05c9f |
| ALT | `env/.stockrc.alt` | b6831d2 |

- ALT 曾因 `pull --rebase` 中断卡在 detached HEAD，已 `git rebase --abort` + 回 main + 重新同步解决；并补充了仓库 git 身份配置。
- ZZ 为独立真相源，不参与 mi_fav 同步，参数仅在本地 .stockrc。
- 远端仓库四实例参数已验证全部落地。

## 四、最终状态验证（四台全部通过）
| 项目 | O3 | O2 | ZZ | ALT |
|---|---|---|---|---|
| BAR_LIMIT=500 | ✅ | ✅ | ✅ | ✅ |
| rebuild 脚本可执行 | ✅ | ✅ | ✅ | ✅ |
| cron 15:35 已加 | ✅ | ✅ | ✅ | ✅ |
| 日志目录存在 | ✅ | ✅ | ✅ | ✅ |

## 五、效果与后续
- **今天 15:35**：四台自动全量 rebuild，30m 拉满 500 根（起点约 8/24）、60m 约 250 根（起点对齐），MACD 遗留影响 <0.01%，三机报告应趋于一致。
- 此后每个交易日 15:35 自动 rebuild 一次，持续保持对齐；盘中 1,31 分仍走增量 `minute-macd run`（尾 16 根回写）。
- 注意：rebuild 会重置一次 MACD 基线（`macd_state`），首次 rebuild 后的下一轮检测可能出现一次"全量上报"，属正常建基线行为。
- 存储影响：单只 60m 从 ~100 根增至 ~250 根，251 只约 6.3 万行（原约 2.5 万），可接受。

## 六、交付说明
`W173_MIN30提到500_收盘统一rebuild_统一prune下限_交付说明.md`

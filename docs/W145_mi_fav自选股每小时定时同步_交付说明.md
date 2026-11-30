# W145 — mi_fav 自选股每小时定时更新并提交同步

> 日期：2026-11-24　执行机：O1（真相源所在机）

## 一、需求与决策

用户要求：mi_fav 仓库里的自选股要定时更新并自动提交同步。经确认两项关键决策：

| 项 | 决策 |
|---|---|
| 真相源 | **O1** 的 `/home/ubuntu/stock/czsc_mi/data/watchlist.json`（251 只，当前最新） |
| 频率 | **每小时一次**（整点 `0 * * * *`） |

## 二、部署架构

此前 mi_fav 仅在沙箱暂存目录推送过一次（commit `4e49e82`），服务器本地无 clone。本次在 O1 落地完整自动化链路：

```
O1 真相源 watchlist.json (251只)
        │ 每小时整点
        ▼
clone: /home/ubuntu/mi_fav  ──git pull --rebase──► 远端 main
        │ 复制 + 差异检测
        ▼
   有差异才 commit → push    （无差异则跳过，不产生空提交）
```

**关键设计**：

- **token 隔离**：GitHub token 单独存于 `/home/ubuntu/.mi_fav_token`（权限 `600`），仓库 remote 用**无 token 的干净 URL** `https://github.com/zengjuly/mi_fav.git`。push/pull 时脚本用 `git -c url.<带token URL>.insteadOf=<干净URL>` 在运行时临时注入，token 不落 `.git/config`、不进日志（脚本内 `redact()` 脱敏）。
- **先 pull 后写**：每次先 `git pull --rebase`，避免远端有新提交时 push 冲突。
- **幂等**：真相源与目标 md5 一致时 `git diff --quiet` 命中，直接跳过，不留空提交。
- **校验**：提交前用 Python 校验真相源是合法非空 JSON 数组，防止脏数据覆盖。

## 三、落地清单（均在 O1）

| 项 | 路径 / 值 |
|---|---|
| 仓库 clone | `/home/ubuntu/mi_fav`（remote 无 token） |
| token 文件 | `/home/ubuntu/.mi_fav_token`（`600`） |
| 同步脚本 | `/home/ubuntu/.sync_mi_fav.sh`（`700`） |
| 运行日志 | `/home/ubuntu/stock/data/logs/sync_mi_fav.log` |
| cron 日志 | `/home/ubuntu/stock/data/logs/sync_mi_fav_cron.log` |
| crontab | `0 * * * * /bin/bash /home/ubuntu/.sync_mi_fav.sh >> .../sync_mi_fav_cron.log 2>&1` |
| 远端 HEAD | `4e49e82`（干净基线，测试提交已清理） |

## 四、验证结果

| 验证项 | 结果 |
|---|---|
| token 认证（O1 `git ls-remote`） | 通过，`push:true` |
| 无变化路径 | 正确跳过提交，日志 `END (no change)` |
| **端到端 commit+push（受控测试）** | 制造无害差异→脚本 commit+push（`rc=0`）→恢复→再次 commit+push（`rc=0`），远端 HEAD 两次推进 |
| 测试提交清理 | `git reset --hard 4e49e82` + force push，远端恢复 `4e49e82` |
| 真相源/仓库 md5 | 完全一致 `53181cbed440b35e741c67abe6ed4447` |
| force update 后下次运行 | `pull --rebase` 正确同步到基线，无 stale 报错 |
| 脚本语法 `bash -n` | 通过 |

## 五、运行后效果

- 每当 O1 自选股发生增删（Web 导入/导出或 CLI 修改 `watchlist.json`），**下一个整点**会自动把 251（或最新只数）只同步到 mi_fav 私有仓库并生成形如 `chore: 同步自选股 watchlist (251 只) 2026-11-24 HH:MM` 的提交。
- 无变化时静默跳过，仓库提交历史清爽。
- 沙箱临时 token 文件已 `shred` 清理。

## 六、注意 / 后续

- 本自动化只在 **O1** 跑。O2（249 只）、alt（251 只）、zz 的本地 watchlist 不参与；如需把它们也统一到 mi_fav 真相源，属另一需求（反向 deploy.sh 下发）。
- token 曾在对话中出现，仓库为 Private；如需轮换，更新 `/home/ubuntu/.mi_fav_token` 一处即可，脚本与 remote 无需改动。
- 查看运行状态：`tail -20 /home/ubuntu/stock/data/logs/sync_mi_fav.log`。

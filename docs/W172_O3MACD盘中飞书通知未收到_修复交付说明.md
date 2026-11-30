# W172 O3 MACD 盘中飞书通知未收到 — 修复交付说明

## 一、问题现象
- O3 盘中未收到 MACD 金叉/死叉飞书通知（O2 正常）。
- 当前时刻 09:33（盘中窗口内），9:31 的 cron 应已触发，但 O3 的 `minute_macd_cron.log` / `minute_macd_watch.log` **完全为空**。

## 二、根因（两个叠加）
1. **cron 日志目录缺失导致任务静默失败**（直接原因）
   - O3 的 crontab 里 MACD 任务重定向到 `>> /home/ubuntu/stock/czsc_mi/logs/minute_macd_cron.log 2>&1`，但该 `logs/` 目录**不存在**。
   - shell 在执行命令前先做重定向，目录不存在 → 重定向失败 → `minute_macd_watch.sh` 根本没启动，且无任何日志（脚本内部的 `mkdir -p logs` 来不及执行）。
2. **MACD 状态基线未建立**（次要）
   - 分钟 K 线是 W171 今早刚初始化的，`macd_state` 无历史对照，首次 `detect` 返回 `first_run=true, event_count=0`（首次全量建基线那次也没跑成）。

排除项：webhook 配置正确——O3 的 `~/.config/czsc_mi/feishu_webhook` 与 O2 **md5 完全一致**（同一飞书群），`server_name=O3`，`webhook_url()` 取值正常。

## 三、修复动作
1. 创建缺失目录 `/home/ubuntu/stock/czsc_mi/logs/`（并确保 `data/logs/` 存在）。
2. 手动执行 `czsc-mi minute-macd run`：同步 251 只（249 成功）→ 检测 **27 个金叉/死叉变更** → `first_run=false`（基线建立）、`notified=true`（飞书已发出，带【O3】标识）。
3. **固化防复发**：
   - crontab 顶部加 `@reboot mkdir -p /home/ubuntu/stock/czsc_mi/logs /home/ubuntu/stock/data/logs` 兜底；
   - 一键脚本 `O3_一键安装脚本_install_o3.sh` 在「创建目录」与「配置 cron」两处补 `mkdir -p`，重装不再踩坑；
   - `crontab_o3.txt` 已同步推送到 `mi_fav.git`（commit `o3/crontab.txt` 变更）。

## 四、验证结果（全部通过）
| 项目 | 结果 |
|---|---|
| cron 重定向 | 模拟执行 exit=0，日志正常写入（原来静默失败） |
| 手动 run | 27 个变更事件，`notified=true` |
| 模拟 cron 脚本执行 | `event_count=6`、`notified=true`、MACD监控结束 rc=0 |
| 飞书群 | 收到带【O3】前缀的多条 MACD 变更通知 |
| 日志目录 | `drwxrwxr-x ubuntu ubuntu`，分钟MACD日志正常增长 |
| 配置同步 | crontab 已推送 mi_fav 仓库 |

## 五、说明
- 此前 9:31 那次未通知属实（任务没跑），已通过手动 run 补发——请查收飞书群【O3】的 MACD 通知。
- 后续每个交易时段窗口（1,31 分 + 14:45）会正常检测，有变更即通知。
- 同类隐患：任何 crontab 里重定向到的日志目录若被删除，都会静默失败；已用 `@reboot` + 一键脚本双重兜底。
- 交付说明：`W172_O3MACD盘中飞书通知未收到_修复交付说明.md`。

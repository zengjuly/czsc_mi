# W179 · 关闭 O2 与 ALT 服务器的飞书通知（2026-11-26 23:xx）

## 一、需求

关闭 **O2**、**ALT** 两台服务器发出的所有飞书通知；O3、ZZ、O1 不受影响。

## 二、原理：一处出口，全局停发

排查确认这两台机器**所有**飞书通知最终都读同一个本地 webhook 文件，且没有环境变量 `FEISHU_WEBHOOK` 覆盖：

| 通知类型 | 触发 | 发送出口 | webhook 来源 |
|---|---|---|---|
| 收盘日报 | cron `0 18 * * 1-5` | `scripts/feishu_notify.py`、`daily_report.sh` 的 curl | `~/.config/czsc_mi/feishu_webhook` |
| 分钟 MACD 金叉死叉 | cron `1,31 9-15` + `14:45` | `mystery/services/feishu.py` → `send_text()` | 同上 |
| 观测条件提醒 | cron `1,31 9-15` `watch_heartbeat.sh` | `watch_service.py` → `feishu.send_text()` | 同上 |
| 后台扫描完成 | Web/CLI 触发 | `scan_notify.py` → `feishu.send_text()` | 同上 |

因此采用**改名备份 webhook 文件**的方式：发送函数读不到 URL 就自动"跳过发送"，不影响日报生成、扫描、MACD 检测、观测判定等任何业务逻辑。

## 三、执行动作

| 服务器 | 原文件 | 改名后（备份） |
|---|---|---|
| O2 | `/home/ubuntu/.config/czsc_mi/feishu_webhook` | `feishu_webhook.OFF_20261126` |
| ALT | `/root/.config/czsc_mi/feishu_webhook` | `feishu_webhook.OFF_20261126` |

权限保持 `600`，webhook URL 内容原样保留在备份文件里，未删除、未泄露。

## 四、验证结果（均通过）

- `feishu.webhook_url()` → 空；`send_text()` → `False`，日志打印"未配置…跳过发送"。
- `feishu_notify.py` → 打印"未配置飞书 webhook，跳过发送（消息预览）"，**退出码 0**（不阻塞 cron 日报链路）。
- `mifav-sync --dry-run` → 同步清单 5 项，webhook 作为 `optional: true` 项打印"跳过(不存在/可选)"，**退出码 0**。该同步为 src→dst 复制、不删除远端，故 O3/ZZ/O1 的 webhook 备份不受影响。
- 全盘扫描各用户 config，仅存在 `.OFF_20261126` 备份，无固定 webhook 文件残留。

## 五、恢复方法（随时可开）

```bash
# O2
mv /home/ubuntu/.config/czsc_mi/feishu_webhook.OFF_20261126 \
   /home/ubuntu/.config/czsc_mi/feishu_webhook

# ALT
mv /root/.config/czsc_mi/feishu_webhook.OFF_20261126 \
   /root/.config/czsc_mi/feishu_webhook
```

改回文件名后下一次发送即自动恢复，无需改代码、无需重启服务。

## 六、备注

- 未修改任何代码、cron 或 mi_fav 配置，故不涉及 git 提交推送与四机代码同步。
- 通知任务本身仍在正常调度运行，只是不往外发，随时可恢复。

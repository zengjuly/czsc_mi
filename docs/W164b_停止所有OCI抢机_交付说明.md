# W164b 交付说明：已申请 PAYG，停止所有 OCI grab

> 时间：2026-11-25 21:38 GMT+8 · 需求：已申请 Oracle PAYG 实例，停止全部 OCI 抢机任务。

---

## 一、结论

全部 OCI grab 已停止，且已移除自启，重启后不会复活。

| 机器 | 处理前 | 处理后 |
|---|---|---|
| **O1** `137.131.49.89:1122` | 进程 `1292651`（父 1292650）、zengjuly `@reboot` 自启 | 进程已终止、自启已删除 |
| **O2** `o2.zzhappyxiaowu.dpdns.org` | 进程 `605969`（父 605966）、zengjuly `@reboot` 自启 | 进程已终止、自启已删除 |
| zz / ALT | 无 grab 进程、无 cron | 无需处理（确认干净） |

---

## 二、执行动作

1. **终止进程**：两机 `pkill -f /home/zengjuly/oci-grab/oci_grab.py`，确认父子进程均退出、`flock` 锁释放。
2. **移除自启**：删除 zengjuly crontab 中的 `@reboot /home/zengjuly/oci-grab/start.sh`，两机该用户 crontab 现已为空。
3. **未动文件**：`/home/zengjuly/oci-grab/` 目录及脚本保留未删（仅停运行 + 去自启），日后如需恢复可直接重启脚本。

---

## 三、验证结果（两机均通过）

| 检查项 | O1 | O2 |
|---|---|---|
| 无 `oci_grab` 进程 | ✅ | ✅ |
| zengjuly crontab 无 oci 项 | ✅ | ✅ |
| `/etc/cron.*` / `/etc/crontab` / spool 无引用 | ✅ | ✅ |
| systemd timer 无 oci | ✅ | ✅ |
| `/etc/rc.local` 无 oci | ✅ | ✅ |

---

## 四、如需恢复（备用）

```bash
# 手动启动一次（不恢复自启）
sudo -u zengjuly setsid /home/zengjuly/oci-grab/start.sh >/dev/null 2>&1 &
# 恢复开机自启
echo '@reboot /home/zengjuly/oci-grab/start.sh' | sudo crontab -u zengjuly -
```

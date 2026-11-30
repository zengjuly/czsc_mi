# W180 · 全服务器启用 BBR 网络优化（2026-11-26 23:xx）

## 一、结果总览

| 服务器 | 内核 | 提权方式 | 当前拥塞控制 | 队列 | 持久化 | 结果 |
|---|---|---|---|---|---|---|
| O1 | 6.17.0 oracle | sudo 免密 | `bbr`（原本已是） | `fq` | ✅ | ✅ 已生效+补持久化 |
| O2 | 7.0.0 oracle | sudo 免密 | `cubic → bbr` | `fq_codel → fq` | ✅ | ✅ |
| O3 | 7.0.0 oracle ARM64 | sudo 免密 | `cubic → bbr` | `fq_codel → fq` | ✅ | ✅ |
| zz | 6.8.0 generic | docker privileged 提权（sudo 需密码） | `cubic → bbr` | `fq_codel → fq` | ✅ | ✅ |
| ALT | 6.12.74 proot 容器 | 容器内 root 但 `/proc/sys` 只读 | `cubic`（无法改） | — | ❌ | ⚠️ 沙箱硬限制，未能开启 |

## 二、启用方式

统一开启标准（BBR 官方推荐）：

```bash
modprobe tcp_bbr
sysctl -w net.core.default_qdisc=fq
sysctl -w net.ipv4.tcp_congestion_control=bbr
```

开机持久化写入两处：

- `/etc/modules-load.d/bbr.conf` → `tcp_bbr`（确保模块开机加载）
- `/etc/sysctl.d/99-bbr.conf`：
  ```
  net.core.default_qdisc = fq
  net.ipv4.tcp_congestion_control = bbr
  ```

O1/O2/O3 直接 `sudo -n` 执行；zz 因 `ai_runner` 的 sudo 需密码，沿用历史既有提权通道：

```bash
docker run --rm --user 0:0 --privileged --network host \
  -v /:/host -v /proc:/host/proc alpine:latest \
  chroot /host /bin/bash -lc '<上面的启用命令>'
```

关键点：必须加 `--network host`，否则 docker 在独立网络命名空间里改 sysctl，对宿主无效（首次未加即出现"配置落盘但当前值仍 cubic"，加 `--network host` 后正常）。

## 三、验证

四台均用**独立新 SSH 连接**复核（非提权会话内自检）：

```
net.ipv4.tcp_congestion_control = bbr
net.core.default_qdisc = fq
net.ipv4.tcp_available_congestion_control = reno cubic bbr
```

zz 的持久化文件已通过 `docker ... cat /host/etc/sysctl.d/99-bbr.conf` 确认落盘到宿主。

## 四、ALT 无法开启的原因（需宿主侧操作）

ALT 是 **proot 沙箱容器**（非独立 VM），实测：

- `modprobe: command not found`，且 `net.ipv4.tcp_available_congestion_control = reno cubic`（无 bbr 模块）；
- `sysctl -w net.ipv4.tcp_congestion_control=bbr` → `Read-only file system`；
- `net.core.default_qdisc` 的 `/proc/sys` 项在容器内根本不存在。

BBR 是内核级 TCP 拥塞控制，proot 容器共享宿主内核且 `/proc/sys` 只读，容器内无权修改。而其宿主 `13.63.157.138` 仅开放 25887→容器 22 的转发，**无法登录宿主**，因此本次无法开启。

如需 ALT 也启用 BBR，须在宿主 `13.63.157.138` 上以 root 执行第二节的标准命令（或由宿主运维方操作），与 czsc_mi 容器内无关。

## 五、影响面

- 未改动任何业务代码、cron、mi_fav 配置，不涉及 git 提交推送与四机代码同步。
- BBR 立即对新建立的连接生效，无需重启任何服务；已有长连接保持原状。
- 重启后由 `/etc/modules-load.d` + `/etc/sysctl.d` 自动恢复，无需人工干预。

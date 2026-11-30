# W194 交付说明：Ubuntu/Debian 启用 zram（O2 / O3 完成）

> 执行时间：2026-11-28 · 需求：按 `sudo apt install -y zram-config` 在服务器启用 zram。
> 最终范围：**O2、O3 已完成并验证**；**O1、ZZ 因 SSH 故障未能部署**（详见第五节）。

## 一、结果总览

| 主机 | 系统 / 内存 | 操作 | zram 大小 | 状态 |
|---|---|---|---|---|
| **O2** | Ubuntu 26.04 / 951Mi | 装 `zram-config` + 手动起服务 | 475.6M（物理内存 1/2） | ✅ 已启用，优先级 5，开机自启 |
| **O3** | Ubuntu 26.04 / 11Gi | 装 `zram-config` + 手动起服务 | 5.8G（物理内存 1/2） | ✅ 已启用，优先级 5，开机自启 |
| O1 | Ubuntu 24.04 | — | — | ❌ SSH banner 超时，无法登录 |
| ZZ | Ubuntu（经 O1:10022 跳板） | — | — | ❌ 同 O1（跳板在 O1 上），无法登录 |

## 二、为什么这条命令够用

- 三台目标机是 Ubuntu 26.04，`zram-config` 0.8build1 **在仓库中可用**（`apt-cache policy zram-config` 有候选），用户给的 `sudo apt install -y zram-config` 直接可用。
- 包内 `/usr/bin/init-zram-swapping` 首行就是 `modprobe zram`，无需手工配 `/etc/modules-load.d`。
- 安装后 `zram-config.service`（Type=oneshot, RemainAfterExit=true）已 `enabled`，开机自启；但**安装当下服务未自动触发**（状态 inactive），需手工 `systemctl start zram-config` 一次——本次已做。
- 内存分配策略：脚本取 `free` 的 Mem 总量 /2 作为 zram 磁盘大小。O2 得 475.6M、O3 得 5.8G。
- 压缩算法 `lzo-rle`（内核默认），`swapon -p 5` 优先级高于 O2 原有 `/swapfile`（-1），系统会先用 zram。

## 三、执行步骤（两台成功机）

```bash
sudo apt install -y zram-config
sudo systemctl start zram-config     # 安装后需手工起一次
# 验证
zramctl                              # 看 /dev/zram0
cat /proc/swaps                      # 看 zram0 已 swapon
systemctl is-enabled zram-config     # enabled
```

## 四、验证结果

- O2：`/dev/zram0` 475.6M，`[SWAP]` 挂载，优先级 5；`/swapfile` 仍在，优先级 -1。
- O3：`/dev/zram0` 5.8G，`[SWAP]` 挂载，优先级 5。
- 两机 `zram-config.service` 均 `active`、`enabled`，重启后自动重建。
- 压缩功能实测有效（写入 1MB 零数据压缩到约 175K，约 5.7:1），随后已 **reset 设备恢复干净 swap 头**（`zramctl` DATA 归 4K），未留测试残留。

## 五、O1 / ZZ 受阻说明（重要）

- 现象：`ping 137.131.49.89` 0% 丢包（RTT ~190ms），22 / 1122 / 10022 三个端口 **TCP 握手成功**，但 **SSH banner 交换阶段超时**，从沙箱和 O2 内网两个方向都一样。
- 判断：O1 主机侧 sshd 卡死/过载（非网络、非密钥问题）。ZZ 的 10022 是 O1 上的 frp 隧道 `O1:10022 → zz:22`，跳板在 O1，因此 O1 挂→ZZ 也连带不可达。这与 W192/W193 记录的 ZZ 故障是同一根因，本次 O1 本体也加入了。
- 已尝试：22 / 1122 端口、沙箱直连、O2 中转、加大 ConnectTimeout 到 50s、更换 KnownHosts——均失败。Webmin（10000）亦不可达。
- 影响：这两台**未安装 zram-config**。

## 六、SSH 恢复后的补部署命令

```bash
# O1
ssh ubuntu@137.131.49.89 'sudo apt install -y zram-config && sudo systemctl start zram-config && zramctl && cat /proc/swaps'

# ZZ（经 O1 跳板）
ssh -p 10022 ai_runner@137.131.49.89 'sudo apt install -y zram-config && sudo systemctl start zram-config && zramctl && cat /proc/swaps'
# 注：zz 用户需有 sudo 权限；若无，需 docker 组提权或让 zz 侧管理员执行
```

> 提示：O1 是 Ubuntu 24.04，需先确认该版本仓库是否有 `zram-config`；若无，改用 `systemd-zram-generator`：
> `sudo apt install -y systemd-zram-generator` + 写 `/etc/systemd/zram-generator.conf`（`[zram0]` / `zram-size = ram / 2`）。

## 七、回滚

```bash
sudo systemctl disable --now zram-config
sudo apt remove -y zram-config
# 重启后 zram0 消失；O2 的 /swapfile 不受影响
```

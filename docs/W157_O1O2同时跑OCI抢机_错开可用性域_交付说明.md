# W157 O1/O2 同时跑 OCI 抢机 · 错开可用性域 交付说明

> 时间：2026-11-24 22:10 GMT+8
> 需求：在 O1、O2 上同时跑 OCI grab 申请，错开可用性域名（Availability Domain）。
> 确认的方案：O1 复用 O2 的同一 OCI 账号凭证；O1 盯 AD-1/AD-2，O2 盯 AD-3。

---

## 1. 结论

已完成部署并验证通过。两机共用同一账号、同一飞书机器人，但**通过 AD 分工 + 服务器标识**实现并行抢机且互不干扰：

| 项 | O1 | O2 |
|---|---|---|
| 主机 | `ubuntu@137.131.49.89:1122` | `ubuntu@129.146.81.231:22` |
| 路径 | `/home/zengjuly/oci-grab/` | `/home/zengjuly/oci-grab/` |
| 账号 | 同一 Phoenix 账号（`us-phoenix-1`） | 同一账号 |
| **负责 AD** | **AD-1、AD-2** | **AD-3** |
| 服务器标识 | `SERVER_TAG=O1` | `SERVER_TAG=O2` |
| 目标 | `TARGET_COUNT=1`，1 OCPU/6G，A1.Flex | 同左 |
| 自启 | zengjuly `@reboot` cron | zengjuly `@reboot` cron（原有） |
| 进程状态 | ✅ 运行中（日志带 `[O1]`） | ✅ 运行中（日志带 `[O2]`） |

"错开可用性域名"按 **AD（可用域）** 理解落地：API 域名 `iaas.<region>.oraclecloud.com` 由 region 决定，同一账号无法错开；能错开且有意义的是三个 AD 的轮询范围。这样每个 AD 同时只有一台机器在打，覆盖全部 3 个 AD，降低互相撞车/触发 429 的概率。

---

## 2. 做了什么

### O1（新部署）
- 建立 `/home/zengjuly/oci-grab/`，从 O2 复制完整工具链：`oci_grab.py`、`start.sh`、`config.env`、`oci_api_key.pem`、`instance_key.pub`、`probe_oci.py`、`config.env.example`。
- 私钥 MD5 校验一致（`d97856d0...`），确认凭证无损复制；权限 `config.env`/`pem` 为 600。
- `config.env`：`ADS=AD-1,AD-2`，新增 `SERVER_TAG=O1`（其余配置与 O2 相同）。
- 新增 zengjuly `@reboot /home/zengjuly/oci-grab/start.sh`，并立即启动。

### O2（改造）
- 上传带服务器标识的新版 `oci_grab.py`，配置改为 `ADS=AD-3`、`SERVER_TAG=O2`（原为三 AD 全轮询）。
- 精确重启 oci_grab 进程（旧 PID 257235/257238 已退出），当前仅一组进程（605966/605969），`flock` 锁持有者为新进程，无重复进程。

### 脚本增强（两机同一版本）
给 `oci_grab.py` 注入 `SERVER_TAG`：
- 全局 `SERVER_TAG` 优先取环境变量 `OCI_SERVER_TAG`，再由各自 `config.env` 的 `SERVER_TAG` 覆盖；
- `log()` 每条日志自动带 `[O1]`/`[O2]` 前缀；
- 飞书日报标题变为 `📊 OCI 抢机日报·O1/O2（日期）`。

这样两机共用一个飞书 webhook 时，日报也能分清来源。AST 语法检查通过。

---

## 3. 验证结果

**O1 日志**（22:05）：
```
[O1] 目标 1 台｜...｜ADs: izLN:PHX-AD-1, izLN:PHX-AD-2
[O1] 当前 0 台，缺 1 台，开始本轮 2 AD 轮询
[O1] ❌ [izLN:PHX-AD-1] HTTP 500：Out of host capacity.
[O1] ❌ [izLN:PHX-AD-2] HTTP 500：Out of host capacity.
[O1] 飞书推送成功：{"StatusCode":0,...,"code":0}
```

**O2 日志**（22:07）：
```
[O2] 目标 1 台｜...｜ADs: izLN:PHX-AD-3
[O2] 当前 0 台，缺 1 台，开始本轮 1 AD 轮询
[O2] ❌ [izLN:PHX-AD-3] HTTP 500：Out of host capacity.
```

- 两机 AD 范围互斥且覆盖 AD-1/2/3 全部；各自单进程、无重复。
- 飞书日报标题实测：`📊 OCI 抢机日报·O1（2026-11-24）`（`SERVER_TAG` 在首次日报前已由 `main()` 注入，时序正确）。
- 当前均返回 `Out of host capacity`（容量不足，非配置问题；今日 O2 全天 507 次申请均如此，429 为 0）。

---

## 4. 需注意的两点

1. **同账号竞态**：两机查的是同一账号的存活实例列表，`TARGET_COUNT=1`。通常一台抢到后，另一台下一轮会看到已有 1 台而跳过，不会重复创建。但若两台在**同一瞬间**都读到 0 台、且各自 AD 同时释放容量，理论上可能各抢到一台（共 2 台）。如需严格只保留 1 台，可把其中一台 `TARGET_COUNT` 思路改为"只盯固定 AD 的空转哨兵"——但抢机场景多一台也在免费额度内，当前按现状保留。
2. **抢到没有即时通知**：脚本目前只在每天 `DAILY_REPORT_HOUR=9` 发一次飞书汇总，成功创建本身不发即时消息。若你想抢到立刻知道，我可以加一条"成功即推飞书（带服务器+AD+实例ID）"的通知。

---

## 5. 运维速查

```bash
# 看日志（带服务器标识）
sudo tail -20 /home/zengjuly/oci-grab/grab.log        # O1 / O2 各自
# 看进程
ps -eo pid,ppid,cmd | grep oci_grab.py | grep -v grep
# 手动启停（flock 防重复，重复执行会跳过）
sudo -u zengjuly setsid /home/zengjuly/oci-grab/start.sh >/dev/null 2>&1 &
sudo kill $(pgrep -f "python3 /home/zengjuly/oci-grab/oci_grab.py" | head -1)   # 需 sudo
# 改 AD 分工：编辑各自 config.env 的 ADS（逗号分隔），重启进程生效
#   O1: ADS=AD-1,AD-2    O2: ADS=AD-3
# 飞书通知来源：config.env 的 SERVER_TAG（O1/O2）
```

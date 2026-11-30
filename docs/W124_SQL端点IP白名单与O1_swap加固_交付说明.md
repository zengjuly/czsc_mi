# W124 SQL 端点加固与 O1 swap 交付说明

> 收尾 W123 遗留项 3（SQL 网关来源 IP 白名单）与遗留项 1（O1 无 swap）。两项均已落地并验证通过，生产数据链路无损。

## 一、改了什么

### 1. O2：`/sql` 端点加来源 IP 白名单（nginx 层）

在 `location /sql` 块内叠加访问控制，**保留原有应用层 token 鉴权**，形成双层防护：

```nginx
location /sql {
    # W124 加固: 仅允许 O1 固定公网 IP (应用层 token 鉴权仍保留)
    allow 137.131.49.89;   # O1 展示端（唯一正式调用方）
    allow 129.146.81.231;  # O2 本机公网 IP（运维自检）
    allow 127.0.0.1;       # 本机回环
    deny all;              # 其他来源一律 403

    proxy_pass http://127.0.0.1:18610;
    ...
}
```

- 依据：O2 nginx access.log 确认 O1 出口 IP 恒为 `137.131.49.89`（固定 IP）；fullchain 无 CDN 前置，`$remote_addr` 即真实来源。
- 前置排查：O2 本地定时任务（日报 / MACD / 自选股同步 / 行情同步）全部直连本地 SQLite，**无任何脚本经 HTTP 走 `/sql`**，故白名单不会误伤本地任务。
- 配置备份：`/etc/nginx/sites-available/czsc-mi.bak.w124.<时间戳>`。
- `nginx -t` 通过，`systemctl reload nginx` 成功。

### 2. O1：新增 1G swap（防内存抖动）

| 项 | 值 |
|---|---|
| swapfile | `/swapfile`，1.0 GiB，`chmod 600` |
| 启用状态 | `swapon --show` 可见，PRIO -2 |
| 开机持久化 | `/etc/fstab` 追加 `/swapfile none swap sw 0 0` |
| 换出倾向 | `vm.swappiness=10`（默认 60，降低的日常换出，仅在内存压力时兜底） |

- 依据：O1 954Mi 内存、可用约 207Mi、此前 **无 swap**；全市场扫描若误在 O1 触发有 OOM 风险。磁盘 35G 空闲，条件充足。
- 采用 `fallocate` 建文件（ext4，秒级），未用 zram/systemd-swap（均未启用，无冲突）。

## 二、验证结果（全部通过）

| 验证项 | 结果 |
|---|---|
| O2 nginx 配置语法 | `nginx -t` OK，reload 成功 |
| O1 带 token 访问 `/sql` | **HTTP 200**，返回 `{"ok":true,"rows":[[1]]}` |
| O1 无 token 访问 `/sql` | **HTTP 401**（应用层 token 鉴权仍在） |
| 外部 IP 访问 `/sql` | **HTTP 403**（nginx 层拒绝，非 token 层） |
| O1 Web 服务 | `czsc-mi-web.service` = active |
| O1 经 shim 读 O2 真实表 | watchlist 53 行 / scan_results 43098 行 / sector_meta 708 行，与 W123 基线一致 |

结论：白名单精确拦截外部来源，O1 正常访问未受影响，端到端数据链路无损。

## 三、回滚（如需）

```bash
# O2：恢复 nginx 配置（用备份覆盖后 reload）
ssh -i ~/.ssh/id_ed25519 ubuntu@129.146.81.231 \
  'CONF=/etc/nginx/sites-available/czsc-mi; ls -t ${CONF}.bak.w124.* | head -1 | xargs -I{} sudo cp {} $CONF && sudo nginx -t && sudo systemctl reload nginx'

# O1：撤销 swap
ssh -i ~/.ssh/id_ed25519 ubuntu@137.131.49.89 \
  'sudo swapoff /swapfile; sudo sed -i "/^\/swapfile /d" /etc/fstab; sudo rm -f /swapfile; sudo sed -i "/^vm.swappiness=/d" /etc/sysctl.conf; sudo sysctl -w vm.swappiness=60'
```

## 四、注意事项

1. **O1 公网 IP 若变更**（当前为固定 IP），须同步更新 O2 白名单，否则 Web 将全部 403。
2. `/reports/`、`/` 路径**不受影响**——白名单仅作用于 `location /sql`。
3. shim（sitecustomize）的 `cursor()` 返回 connection 自身（W123 既有设计），取数请用 `conn.execute(sql).fetchone()`；这与本次加固无关，仅为排查时的接口提示。
4. 此前日志中出现过外部 IP `106.53.9.193` 的 curl 探测请求，本次加固后此类来源已被 403 拦截。

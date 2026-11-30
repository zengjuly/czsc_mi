# W105：O2 轻量节点部署 + swap 扩容 + 去 Hermes 内存优化

> 日期：2026-11-19 ~ 20　版本：v0.10.61　commit：`4127db1`

## 一、目标

1. 在 O2（Oracle 免费机，2核 / 951Mi / 45G）部署 czsc_mi；
2. 增加 swap 并优化内存，应对 951Mi 硬约束；
3. 去掉 Hermes 依赖，飞书通知独立集成（承接上轮讨论）。

## 二、O2 部署结果（全部就绪）

| 组件 | 状态 | 说明 |
|---|---|---|
| swap | ✅ | 2G swapfile，`swappiness=10`，已写 `/etc/fstab` 持久化 |
| Python | ✅ | Python 3.14.4 + venv（`/home/ubuntu/stock/venv`） |
| 依赖 | ✅ | pandas 3.1.1 / czsc 1.0.2 / streamlit 1.67 / duckdb 2.0 / mootdx / baostock / pypinyin 0.55 |
| 主程序 | ✅ | czsc_mi v0.10.61（从 O1 打包源码部署，私有库无需在 O2 clone） |
| 数据库 | ✅ | 瘦身库 1.5G（原库 3.3G），`quick_check: ok`，日K 300万行 + 分钟K 5.6万 + 自选 53 |
| 行情数据源 | ✅ | SSH 隧道 `tdx-tunnel.service`：O2 本地 8080 → zz(O1) 8080，开机自启+断线重连 |
| 飞书通知 | ✅ | 统一 webhook（`~/.config/czsc_mi/feishu_webhook`） |
| Web 服务 | ✅ | `czsc-mi-web.service`，端口 18601，`MemoryMax=700M`，healthz 200 |

## 三、swap 与内存优化（针对 951Mi）

### 3.1 已实施的优化

1. **swap 扩容**：2G swapfile + `swappiness=10`（降低热页反复换入换出）。加 swap 后可用内存从 ~640Mi 提升到 ~1.9G（含 swap）。
2. **Web 内存硬限制**：`MemoryMax=700M`，防止 Streamlit 吃满内存拖垮整机。当前实际占用仅 ~87MB。
3. **数据源不本地化**：tdx-api 不装 Docker（O2 装不了、也占内存），改用 SSH 隧道复用 O1 的 tdx-api。
4. **去 Hermes**：省掉独立 venv + git 仓库（几百 MB）和一层 subprocess 调用（详见第四节）。
5. **瘦身数据库**：日K按日期裁剪到 2025 年至今（300万行），库从 3.3G → 1.5G，降低 SQLite 查询内存压力。

### 3.2 内存实测（关键结论）

| 场景 | 内存占用 | 结论 |
|---|---|---|
| Web 常驻 | 87MB（限 700M） | 极轻 |
| 单只分析（000001 平安银行） | 峰值 ~345Mi，swap 仅用 63Mi | ✅ 完全够用 |
| 分钟 MACD detect（53只自选） | ~345Mi | ✅ 完全够用 |

**回答"分析是否需要大内存"**：单只分析是 KB 级数据（单票 K 线用完即弃），内存可忽略；全量扫描在 W89 优化后 `MemoryMax=900M` 可跑完。O2 的真正约束不是"分析耗内存"，而是 951Mi 无法同时容纳 Web(700M) + 全量扫描(900M)——两者必须错峰。

### 3.3 O2 定位建议

- ✅ **适合**：Web 浏览、单只分析、分钟 MACD 监控、查询节点
- ❌ **不适合**：全市场全量扫描（内存撑不住，且 O1 已在跑）
- 建议 O2 作为**轻量备用/查询节点**，重活仍在 O1。

## 四、去 Hermes 改造（v0.10.61）

### 4.1 改动内容

| 文件 | 改动 |
|---|---|
| `mystery/services/feishu.py`（新增） | 统一飞书 webhook 出口，纯标准库（urllib+json），零外部依赖；webhook 来源：env `FEISHU_WEBHOOK` > `~/.config/czsc_mi/feishu_webhook` |
| `mystery/services/minute_macd.py` | 删除 `subprocess`/`_HERMES`/`_HERMES_TARGET`，`send_notification()` 改调 `send_text()` |
| `tests/test_w105_feishu.py`（新增） | 6 个单测：webhook 读取、发送成功/失败、源码级"无 Hermes"断言 |
| `pyproject.toml` | 版本 0.10.60 → 0.10.61 |

### 4.2 通知通道差异（重要）

- **改造前**：Hermes `hermes send` → 飞书**私聊 DM**（`feishu:oc_76e8...`）
- **改造后**：飞书**群机器人 webhook**（发到 webhook 绑定的群）

两种取舍：群可见、团队共享，适合"金叉死叉提醒"这类信号；若仍需私聊 DM，需改用飞书自建应用 API（本次未采用）。

### 4.3 验证

- O1 专项测试：17 passed（飞书 6 + 分钟MACD 11）
- O2 全量非集成测试：100% 通过（除 1 个历史测试硬编码 O1 路径 `test_w86_accumulation.py`，与本次改动无关）
- O1/O2 新代码实测 `minute-macd detect --no-notify` 均正常

## 五、待确认事项

1. **分钟 MACD cron 未在 O2 启用**：O1 的 cron（`1,31 9-15 * * 1-5`）仍在跑。若 O2 也启用会**重复通知 + 状态表分叉**。故 O2 脚本已就位但不装 cron，作为备用节点。需要切换时执行：
   ```bash
   crontab -l 2>/dev/null | grep -v minute_macd_watch > /tmp/c
   echo '1,31 9-15 * * 1-5 /bin/bash /home/ubuntu/stock/czsc_mi/scripts/minute_macd_watch.sh >> /home/ubuntu/stock/czsc_mi/logs/minute_macd_cron.log 2>&1' >> /tmp/c
   crontab /tmp/c
   ```
   切换前应先停用 O1 的 cron。
2. **在线数据源 key**：`.stockrc` 的 `HITHINK_FINANCE_API_KEY` 留空；当前查询/分析走本地库缓存 + tdx-api 隧道，够用。若需在线补数再填。
3. **Web 公网入口**：O2 的 Web 只监听 127.0.0.1:18601，未配 nginx 反代/公网域名。需要外部访问时再配（参考 O1 的 nginx 18501 反代方案）。
4. **安装脚本更新**：W104 的 `scripts/install/install_czsc_mi.sh` 仍含 hermes 步骤，后续可从脚本中移除（本次未改，因 O2 未用该脚本直接安装）。

## 六、关键路径速查

| 项 | O2 路径 |
|---|---|
| 项目 | `/home/ubuntu/stock/czsc_mi` |
| venv | `/home/ubuntu/stock/venv` |
| 数据库 | `/home/ubuntu/stock/data/db/mystery_cache.db` |
| 环境配置 | `/home/ubuntu/stock/.stockrc` |
| 飞书 webhook | `/home/ubuntu/.config/czsc_mi/feishu_webhook` |
| 隧道 key | `/home/ubuntu/.ssh/o1_tunnel_key` |
| systemd 服务 | `~/.config/systemd/user/{czsc-mi-web,tdx-tunnel}.service` |
| 管理命令 | `systemctl --user {start,stop,restart,status} czsc-mi-web` |

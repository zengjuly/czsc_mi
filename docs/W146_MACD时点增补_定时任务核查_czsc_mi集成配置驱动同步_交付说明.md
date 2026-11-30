# W146 — MACD 时点增补 / 定时任务核查 / czsc_mi 集成配置驱动的 mi_fav 同步

> 日期：2026-11-24　涉及：O1 / O2 / ALT / zz（代码真相源）　czsc_mi 提交：`638bf39` + `43ab7a1` + `2b63e19`

## 一、需求1 — MACD 定时任务核查 + 增加 11:31 / 14:45 检测

### 核查结论：任务确实在执行

| 机 | cron | 状态 |
|---|---|---|
| O2 | `1,31 9-15 * * 1-5` | ✅ 昨天 14:01/14:31/15:01/15:31 全跑，`rc=0`，有金叉死叉事件并飞书通知 |
| ALT | `1,31 9-15 * * 1-5` | ✅ 昨天跑到 15:31；但 `fail=251`（数据源对 alt 出口 IP 限流，与部署无关）|
| O1 | 不跑 MACD | 设计如此（O1 是真相源/代码主机，MACD 监控在 O2/ALT）|

### 时点处理

- **11:31（上午收盘后）**：已被现有 `1,31 9-15` 覆盖，脚本内窗口 `931–1131` 含 11:31，**无需新增**。
- **14:45**：原 cron 无此时点，脚本内窗口 `1331–1531` 已含 1445，故只加 cron 即可。

已在 **O2 与 ALT** 各增一行（与原有 `1,31` 行并存）：
```
45 14 * * 1-5 /bin/bash .../minute_macd_watch.sh >> .../minute_macd_cron.log 2>&1
```

## 二、需求2 — ALT 定时任务核查

**全部在执行**，crontab 完整：行情库同步(17:30)、收盘日报(18:00)、每周自选股(周日10:00)、分钟 MACD(1,31 盘中)、acme 证书续签(0,6,12,18)、tdx-web 守护(每分钟)。
> 唯一问题是 MACD 数据源限流导致 `fail=251`，非任务未执行；等待限流解除即可自然恢复。

## 三、需求3 — czsc_mi 集成配置驱动的 mi_fav 同步（实例无关）

### 设计理念

用户要求「czsc_mi 集成此功能，不关注有几个部署实例，只根据配置同步配置」。实现为：

- **通用同步引擎** `mystery/services/mifav_sync.py` + CLI 子命令 `czsc-mi mifav-sync`；
- **同步清单** `config/mifav_sync.yaml` 用 `${ENV}` 占位声明 `{src, dst, only, optional}`；
- **各机差异全部由 `.stockrc` 环境变量注入**（`MI_FAV_INSTANCE` / `MI_FAV_REPO_DIR` / `MI_FAV_TOKEN_FILE` / 各 src 路径）——代码里没有任何主机/IP/实例名硬编码；
- **真相源保护**：watchlist 项 `only: [o1]`，杜绝 O2(249)/ALT(251) 覆盖 O1(251)。

新增一台部署实例：只需在 `.stockrc` 设好变量 + clone 仓库 + 放 token + 加一条 cron，**不改代码、不改清单模板**。

### 引擎行为

`pull --rebase` → 按清单复制 → 字节比对 → **有差异才 commit+push**（幂等，无变化跳过）→ push 失败自动 rebase 重试 3 次；token 运行时临时注入 URL、不落 `.git/config`、日志脱敏。

### 部署落地（三机各每小时整点）

| 机 | instance | 同步内容 | clone 路径 | token |
|---|---|---|---|---|
| O1 | `o1` | watchlist(真相源) + `.stockrc.o1` + web_auth.o1 + webhook.o1 | `/home/ubuntu/mi_fav` | `/home/ubuntu/.mi_fav_token` |
| O2 | `o2` | `.stockrc.o2` + web_auth.o2 + webhook.o2（**无 watchlist**）| `/home/ubuntu/mi_fav` | `/home/ubuntu/.mi_fav_token` |
| ALT | `alt` | `.stockrc.alt` + web_auth.alt + webhook.alt（**无 watchlist**）| `/root/mi_fav` | `/root/.mi_fav_token` |

O1 原 W145 的独立脚本 `.sync_mi_fav.sh` 的 cron 已**移除**，统一由 `czsc-mi mifav-sync` 接管。

### 过程中修复的两个真实 bug（均已提交推送）

1. `43ab7a1`：dry-run 误把变更写入 clone，导致 `pull --rebase` 被 unstaged changes 阻断 → 改为 dry-run 不落盘 + pull 前 `checkout -- .`。
2. `2b63e19`：`checkout` 无法清理 untracked 的同步文件副本，`_same_file` 命中后误判「无变化」→ 新增实例配置永远推不上去 → pull 前加 `git clean -fd`。

### 验证结果

| 项 | 结果 |
|---|---|
| 单测 `tests/test_mifav_sync.py`（8 项，zz venv） | ✅ 全通过 |
| CLI `mifav-sync --help`（三机） | ✅ 正常 |
| dry-run（三机） | ✅ O1 识别出 4 项/3 项待变更、O2 3 项、ALT 3 项；watchlist 仅 O1 出现 |
| 真实 push（O1/O2/ALT） | ✅ 均 `status=pushed`，逐机 commit 到远端 |
| 幂等复跑（O1） | ✅ `no_change`，不产生空提交 |
| 并发衔接（O2 刚 push 后 ALT 接着 push） | ✅ rebase 正常，无冲突 |
| 远端 watchlist | ✅ 仍 251 只真相源，**未被覆盖** |
| 远端文件树 | ✅ `.stockrc.o1/.o2/.alt` + 各 token 后缀齐全 |
| 四机代码 md5 | ✅ 一致（czsc_mi 远端 HEAD `2b63e19`）|

远端 mi_fav 提交链：`b08aa59`(o2) ← `cb47d24`(o1) ← `977affe`(alt) ← `0739926`(o2) ← `4e49e82`(init)。

> 安全：GitHub token 曾在 mi_fav 暂存目录出现，仓库 Private；如需轮换，改三机 `.mi_fav_token` 一处即可，代码与 remote 无需改动。沙箱临时 token 文件已 `shred`。

## 四、关于后台任务台账表格（追问确认）

W143 已实现并部署的「统一台账表格」代码路径完整：`_render_bg_tasks()` → `_render_merged_ledger()`，在**全市场扫描 / 板块 / 系统状态**三页展示，列含 **详情↗**（新标签打开结果）与 **Excel⬇**（下载随扫描生成的报告），两表按 `job_id` 关联去重、按启动时间倒序最多 30 行。本次未改动该表格；若你实际页面看不到，请告知具体哪个页面/现象，我再定位。

# W151 交付：一键启停脚本 + ALT 日报修复 + Nodaroo 评估

> 日期：2026-11-24　｜　涉及：zz / O1 / O2 / ALT　｜　czsc_mi 提交：`1d956f8`

---

## 需求 1：一键启停脚本（O1/O2 继续运行，未停用）

新增 `czsc-taskctl.sh`，已分发三机（O1/O2 在 `~/czsc-taskctl.sh`，ALT 在 `/usr/local/bin/czsc-taskctl.sh`）。**只提供能力，未执行停用——O1/O2 现状保持不变。**

```
czsc-taskctl.sh status              # 看各任务启用/禁用状态
czsc-taskctl.sh list                # 列出可管任务
czsc-taskctl.sh stop  <任务|all>     # 停用
czsc-taskctl.sh start <任务|all>     # 启用
```

- 可管任务：`macd` / `daily` / `weekly` / `mifav` / `marketdb` / `all`
- **精准操作**：只给 crontab 中 czsc_mi 相关行加/去 `# TASKCTL-DISABLED ` 标记，**不碰 tdx-web-guard、acme 等非 czsc_mi 任务，不 kill 任何服务**。
- **ALT 双路治理**：ALT 除 crontab 外还有 supervisor 内联调度，脚本用开关文件 `/opt/stock/.supervisor_sched_disabled` 精确关停内联路（已同步改 `alt-supervisor.sh`：开关只跳过任务触发，xray/cron/nginx/web 保活照常）。这样上一轮定位的"双重调度抢锁"可一键切掉其中一路。

验证：本地模拟 crontab 测 stop/start 精准加去标记、status 准确；ALT 实测 `stop all` 后调度日志 25 秒内无新增触发（15→15 行）、4 个保活进程全在，`start all` 后全部恢复。

| 机 | 受管任务现状 |
|---|---|
| O1 | 仅 mifav（符合设计：真相源不跑 MACD） |
| O2 | macd/daily/weekly/mifav/marketdb 全启用 |
| ALT | 全启用 + supervisor 内联调度 ENABLED |

---

## 需求 2：ALT 18:00 日报失败（`/opt/.stockrc` 不存在）— ✅ 已修复并验证

**根因**：ALT 的 `.stockrc` 在 `STOCK_DIR`（`/opt/stock/.stockrc`），而 zz/O1/O2 在 `BASE_DIR`。`daily_feishu.sh`、`minute_macd_watch.sh` 早已做双位置探测，但 `daily_pipeline.sh` 第 32 行直接 `source $BASE_DIR/.stockrc`（= `/opt/.stockrc`，不存在）→ pipeline rc=1。`daily_report.sh`/`weekly_shares.sh`/`start_web.sh` 有同样隐患。

**修复**：zz 真相源统一给这 4 个脚本加双位置探测（`CFG_DIR` 兜底），提交 `1d956f8` 推送；分发 O2/ALT（base64 落地，md5 一致）。

**单测**：新增 `tests/test_w151_stockrc_probe.py`（5 项），静态守卫 6 个脚本探测逻辑 + 模拟两种布局实跑验证；连同 `test_script_path_probe.py` 共 8 项全绿。

**端到端验证**：ALT 重跑日报，`1/5 同步 5224 只`→`5/5 扫描`→`✅ 完成`，**pipeline 返回码 0，飞书发送成功**，18:44:48 结束。

> 附带说明：ALT 的板块指数同步 688 个空返回、git push 报告失败，是 ALT 数据源限流/报告仓库的历史问题，脚本设计上不阻塞主流程，不影响日报与通知。

---

## 需求 3：Nodaroo Python.generic 集成评估

完整报告见 `/workspace/W151_Nodaroo_Python.generic集成czsc_mi可行性评估.md`。核心结论：

- **Nodaroo 不是 VPS**，是 Pterodactyl/Heliactyl 游戏面板的 Python.generic egg：无 root/无 Docker、单前台进程、靠面板 cron 变量与 pip 启动装依赖、带 SFTP。
- 免费档 6GB RAM / 2 核 / 50GB 存储；czsc_mi 主库 3.4GB、需本地 8080 tdx 隧道、依赖系统 cron/supervisor —— **全栈复刻不可行**。
- 推荐 **轻量分析端**方案（直连公网数据源 + 进程内定时 + 结果飞书），并先做 5 项 PoC（Python 3.13 兼容性、数据源可达、定时替代、持久化、保密备份）。
- 服务商 2026-11 才上线、备份自理，不适合放唯一真相源。

---

## 变更清单

| 项 | 位置 |
|---|---|
| 4 脚本双位置探测 | zz 提交 `1d956f8`；O2/ALT 已同步 |
| 单测 | `tests/test_w151_stockrc_probe.py`（zz，8 项全绿） |
| 一键启停脚本 | O1 `~/czsc-taskctl.sh`、O2 `~/czsc-taskctl.sh`、ALT `/usr/local/bin/czsc-taskctl.sh` |
| ALT supervisor 开关改造 | `/usr/local/bin/alt-supervisor.sh`（备份 `.bak.w151`） |
| 评估报告 | `/workspace/W151_Nodaroo_Python.generic集成czsc_mi可行性评估.md` |
| 本说明 | `/workspace/W151_一键启停_日报修复_Nodaroo评估_交付说明.md` |

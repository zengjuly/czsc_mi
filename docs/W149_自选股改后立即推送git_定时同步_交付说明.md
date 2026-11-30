# W149：自选股修改后立即推送 git 远端 + 定时从服务器同步

> 日期：2026-11-24　czsc_mi 提交：`575ab3d`（主体）、`32fec9e`（O2 无环境修复）
> 前置：W148（`2480381` 自选股各实例各自维护）
> 涉及：zz（代码真相源）/ O1 / O2 / ALT 四机

---

## 需求（用户确认口径）

| 项 | 确认结果 |
|---|---|
| 触发时机 | **每次变更后立即 commit & push**；定时仍走 `git pull --rebase + push` |
| 多机数据 | **各自独立**：各实例写仓库内 `watchlist/watchlist.<实例>.json`，互不覆盖 |
| 推送范围 | **全部配置**：watchlist + `.stockrc` + `web_auth` + `feishu_webhook`（按实例后缀） |

现有 `mifav-sync` 引擎本就具备 `pull --rebase + push` 与全部配置项、每小时 cron 也在，
本次只补上「**写盘后立即触发**」这一环，并做并发/防抖/环境自足加固。

---

## 实现

### 1. 写盘后自动触发钩子（新模块 `mystery/services/mifav_autosync.py`）

- **唯一挂点**：`mystery/services/watchlist.py` 的 `_write_items()` 写盘成功后调用 `maybe_trigger()`。
  `_write_items` 新增 `notify` 参数（默认 `True`）；两处「读时自动升级写回」显式传 `notify=False`，
  避免首次加载误把默认 6 只推到远端覆盖 251 只真相源。
- **内容防抖**：对待写文件做 sha256，与 `data/.mifav_autosync_state.json` 记录比对，
  内容未变不重复拉起 git 进程（天然幂等）。
- **后台异步**：`subprocess.Popen(['/bin/bash','-c', ...], start_new_session=True)`，
  脱离 Web 进程、不阻塞页面；日志追加到 `data/logs/mifav_autosync.log`。
- **环境自足（关键修复 `32fec9e`）**：钩子用纯文本解析 `.stockrc`（`_stockrc_env()`）取出
  `MI_FAV_INSTANCE` / `MI_FAV_AUTOSYNC`，**不依赖 Web 父进程是否 source 过环境**。
  子进程命令行仍 `set -a; source .stockrc; set +a; ... czsc-mi mifav-sync --reason ...`，
  所以真正的同步拿到完整环境。O2 的 Web 进程没有 `MI_FAV_*` 环境变量，此修复保证它照样触发。
- **可开关**：`MI_FAV_AUTOSYNC=0`（环境变量或 `.stockrc` 内）即关闭；未配 `MI_FAV_INSTANCE` 视为非部署环境跳过。
- **异常隔离**：`maybe_trigger` 全程 try/except，任何失败只记日志，绝不影响自选股保存主流程。

`.stockrc` 探测覆盖各机布局：`../.stockrc`（O1/ALT）、`../../.stockrc`（O2）、`~/.stockrc`、显式 `MI_FAV_STOCKRC`。

### 2. 并发锁（`mystery/services/mifav_sync.py`）

CLI `cmd_mifav_sync` 外包 `_SyncLock`（`fcntl.flock`，锁文件 `/tmp/mifav_sync_<实例>.lock`），
让「立即同步」与「每小时 cron」串行执行，避免两个 git push 并发冲突。CLI 新增 `--reason` 参数（仅日志）。

---

## 验证结果

### 单测（zz venv，16 项全绿）

`tests/test_mifav_autosync.py`（9 项：开关、无实例、防抖、内容变化重触发、无 stockrc、
异常隔离、后台进程命令行、`.stockrc` 解析）+ `tests/test_mifav_sync.py`（7 项，W146 回归）。

### 端到端实测（三机逐一，均通过）

| 机 | 写盘 | 触发日志 | 远端提交 | 现场 |
|---|---|---|---|---|
| O1 | 加/删各一次（251→252→251） | `trigger(watchlist_changed) instance=o1` | `357132f` / `b592f3a` | 已恢复 251 |
| O2 | 加/删各一次（249→250→249），**且清空父进程 MI_FAV_\*** 模拟 Web | `instance=o2`（从 .stockrc 自解析） | `71ebd3a` / `3e0da7a` | 已恢复 249 |
| ALT | 加/删各一次（251→252→251） | `instance=alt` | `9b45543` / `07954e2` | 已恢复 251 |

每次写盘后约 8 秒内完成 pull --rebase + push，日志形如：
```
=== 2026-11-24 13:10:10 trigger(watchlist_changed) instance=o2 ===
[o2] 同步清单 4 项 -> https://github.com/zengjuly/mi_fav.git
变更: watchlist/watchlist.o2.json
已提交并推送: chore(mifav): o2 同步本机配置 (1 项) 2026-11-24 13:10
```

### 部署一致性

四机（zz/O1/O2/ALT）三个核心文件 md5 完全一致：
- `mifav_autosync.py` = `403532e9...`
- `watchlist.py` = `a7187833...`
- `mifav_sync.py` = `dfcf9721...`

各机备份了 `*.bak.w149`。Web 进程均已重启加载新代码（O1/O2 `systemctl --user restart czsc-mi-web`；
ALT 由 supervisor 于 13:18:30 自动拉起）。

### 定时链路未破坏

- O1/O2 crontab：`0 * * * * ... czsc-mi mifav-sync --instance o1/o2` 仍在；
- ALT supervisor：整点 `mifav_${DAY}_${HHMM}` 内联调度仍在；
- 远端 mi_fav HEAD `07954e2`，watchlist 四份文件齐全：`o1=251 / o2=249 / alt=251 / watchlist.json(历史存档)`。

---

## 用户侧说明

- 在**任意一台机器的 Web 页改自选股**（增删/导入/持仓标记），约几秒内即自动同步到该机的
  `mi_fav` 仓库专属文件；同时仍保留每小时整点 `pull --rebase + push` 定时兜底。
- 三台机器各自独立，互不覆盖：O1 改 O1 的、O2 改 O2 的、ALT 改 ALT 的。
- 若临时不想自动推送，在对应 `.stockrc` 设 `export MI_FAV_AUTOSYNC=0` 并重启 Web 即可（定时仍生效）。
- 排查：`tail -20 <repo>/data/logs/mifav_autosync.log` 看即时触发，`.../mifav_sync_cron.log` 看定时。

> 备注：测试期间产生的临时提交（加/删测试股）已恢复数据现场；这些提交留在 mi_fav 历史里，
> 但三份 watchlist 内容与测试前一致（只数 251/249/251）。

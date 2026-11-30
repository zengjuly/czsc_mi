# W161 交付说明：观测条件纳入 mi_fav Git 同步（GitHub 可见可追溯）

> 时间：2026-11-25 · 性质：能力增强 · 提交：`646a2f1`（W161）+ `febabe0`（W161b）

## 一、诉求

用户反馈：「我更新了观测条件，GitHub 上没有更新」。核查确认：观测规则原本只存各实例本地 DB（`watch_rule`/`watch_condition`），不像自选股走 mi_fav 仓库 git 同步。用户选择「纳入 Git 同步（推荐）」：像自选股那样，改动即 commit/push，各实例按后缀独立维护，GitHub 可见可追溯。

## 二、方案（完全复用 W146/W148/W149 自选股同步机制，零新增基建）

| 维度 | 自选股（既有） | 观测规则（本次 W161） |
|---|---|---|
| 本机文件 | `data/watchlist.json` | `data/watch_rules.json`（新增，由 watch_sync 导出） |
| 仓库路径 | `watchlist/watchlist.<实例>.json` | `watch/watch_rules.<实例>.json`（新增清单项） |
| 改动即推 | `_write_items` → mifav_autosync | 规则增删改 → `watch_sync.sync_after_change` → 同一 autosync |
| 定时任务 | 每小时 `mifav-sync`（已覆盖新清单项，无需改 cron） | 同左 |
| 实例隔离 | 按 `MI_FAV_INSTANCE` 后缀 | 同左 |

## 三、改动内容

**新增 `mystery/services/watch_sync.py`**：
- `export_rules(db)` / `rules_to_text(db)`：从 DB 导出规则**定义**为 JSON（symbol/name/logic/reason/enabled/notify + conditions），不含 id/命中状态/时间戳等本地运行态，避免跨实例污染。
- `write_rules_file(db)`：写到 `MI_FAV_WATCH_RULES`（缺省 `data/watch_rules.json`）。
- `sync_after_change(db, reason)`：写文件 + 触发 mifav_autosync 后台推送，异常隔离。
- `import_rules(db, payload, mode=replace|merge)` + `import_rules_file`：从 JSON 回灌本地 DB（双向拉取方向）。

**其余改动**：
- `config/mifav_sync.yaml`：加 `watch/watch_rules.${MI_FAV_INSTANCE}.json` 项（optional）。
- `watch_view.py`：新增/编辑/删除规则后调 `_sync_rules`（异常隔离）。
- `watch_cli.py`：`watch add/update/delete` 后触发同步；新增 `watch-sync export/import` 子命令。
- `mifav_autosync.py`（W161b）：`maybe_trigger`/`_state_path` 加可选 `state_key`，观测规则传 `watch_rules`，与同目录 watchlist 的防抖 state 隔离（否则两者 hash 互相覆盖、判断错乱）。
- 各机 `.stockrc`：加 `export MI_FAV_WATCH_RULES=.../data/watch_rules.json`（已备份 `.stockrc.bak.w161`）。

## 四、验证结果

| 项 | 结果 |
|---|---|
| 提交推送 | `646a2f1`、`febabe0` 均已 push（注：remote 的 PAT URL 写法致 git push 常超时，改用显式 token URL 推送成功） |
| 单测（三机） | W161 5 项 + W160/W156 回归，全绿 |
| CLI 注册 | `watch-sync {export,import}` 可用 |
| 清单解析 | `resolve_items('alt')` 正确含 `watch/watch_rules.alt.json` |
| **改动即推送（真实端到端）** | ALT CLI 加规则 → 自动导出(count 3) → 后台 mifav-sync → GitHub commit `b509e04`，仓库规则数 2→3；删规则 → 自动推 `4513a3f`，恢复 2 条 |
| 双向 import | 从 GitHub 格式文件回灌临时库成功（2 条，symbol/name 正确） |
| O2 导出 | 正常（当前 0 条规则，符合其独立状态，不会覆盖 ALT） |
| 三机 Web | ALT/O2 HTTP 200，均已重启加载新代码 |

## 五、关键说明

1. **当前 GitHub 状态**：mi_fav 仓库 `watch/watch_rules.alt.json` = ALT 的 2 条真实规则（许继电气 000400.SZ、船舶 sh600150），O2 为 0 条。以后在任意实例 Web/CLI 增删改观测规则，会自动推送到各自后缀文件。
2. **各实例独立**：与自选股一致，ALT/O2/O1 各自维护自己的规则文件，互不覆盖。没有单一真相源。
3. **双向**：自动方向是「本机→GitHub」（改动即推 + 每小时定时）；反向「GitHub→本机」提供手动命令 `czsc-mi watch-sync import [--infile ...] [--mode replace|merge]`，用于换机恢复/镜像，默认不自动拉取以免覆盖本机手动改动。
4. **zz 无 MI_FAV 配置**：zz 是真相源，代码走 czsc_mi 仓库直推，不经 mi_fav；观测规则同步只在配了 `MI_FAV_INSTANCE` 的实例（O1/O2/ALT）生效。

## 六、分发

W161（5 文件）+ W161b（4 文件）经 scp/base64 + md5 严格校验分发到 O2、ALT；ALT proot 下 tar 需加 `--no-same-owner`（否则 owner 还原失败）；清 pycache、重启两机 Web。所有文件 md5 与 zz 真相源一致。

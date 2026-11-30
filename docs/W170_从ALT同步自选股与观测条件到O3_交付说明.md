# W170 从 ALT 同步自选股与观测条件到 O3——交付说明

## 一、需求

把 ALT 的自选股（251 只）与观测条件（2 条规则）同步到 O3。

## 二、前置架构确认

- ALT：`MI_FAV_INSTANCE=alt`，数据文件 `/opt/stock/czsc_mi/data/watchlist.json`、`watch_rules.json`；仓库对应 `watchlist/watchlist.alt.json`、`watch/watch_rules.alt.json`，md5 与本地一致（ALT 本身已是同步源头）。
- O3：`MI_FAV_INSTANCE=o3`，数据文件 `~/stock/czsc_mi/data/watchlist.json`（同步前 249 只旧数据）、`watch_rules.json`（同步前 `count:0`）。仓库对应 `o3/` 目录。
- 格式兼容：watchlist 均为 list；watch_rules 均为 `{schema,kind,count,rules}` dict；ALT/O3 的 `watch_service.py` md5 完全一致；`logic` 字段 AND/OR 都被支持（代码 `.upper()`）。

## 三、执行步骤

1. 从 ALT scp 下载两份数据文件（md5：`b69e418a…` / `2385aada…`）。
2. 上传 O3 `/tmp/`，md5 校验一致。
3. 备份 O3 原文件为 `watchlist.json.bak.w170_<时间戳>`、`watch_rules.json.bak.w170_<时间戳>`。
4. 覆盖 O3 本地 JSON 数据文件为 ALT 版本。
5. 观测规则回灌 DB：`czsc-mi watch-sync import --infile <file> --mode replace` → `{added:2, removed:0}`。
6. 自选股导入：`czsc-mi watchlist import --infile <file>` → `{added:0, skipped:251, total:251}`（DB 已有全部 symbol，merge 去重；关键是本地 JSON 已从 249 旧数据更新为 ALT 的 251 只）。
7. mi_fav 同步：覆盖文件后 autosync 后台自动提交（commit `8540d1d`，08:30），仓库 `o3/watchlist.json`、`o3/watch_rules.json` md5 与本地、ALT 三方一致。
8. 重启 O3 Streamlit（PID 37625 → 39950）清缓存。

## 四、验证（端到端，页面读取口径）

| 验证项 | 结果 |
|---|---|
| 页面自选股数 | **251**，样例：中炬高新、TCL科技、中联重科（ALT 数据） |
| 页面观测规则数 | **2** |
| 规则 1 | `sh600150` 船舶，AND，1 个条件（macd/weekly/golden） |
| 规则 2 | `000400.SZ` 许继电气，OR，3 个条件 |
| 仓库 o3/ 与本地/ALT md5 | 三方一致 |
| O3 Web 域名 HTTP | 200 |

## 五、备注

- 同步是"覆盖式"（replace）观测规则，O3 原有规则（JSON 显示为空）已被 ALT 的 2 条替代。
- 自选股是 merge 去重，未删除 O3 DB 里已有的任何 symbol；本地 JSON 文件已是 ALT 完整 251 只。
- 后续 O3 若改动自选股/观测规则，会通过各自 autosync 即时推送到 `o3/` 目录，与 ALT 各自独立（不会互相覆盖）。

## 六、请用户确认

强刷 O3 页面：「自选股」应为 251 只（含中炬高新、TCL科技等）；「观测条件」应有 2 条（船舶、许继电气）。

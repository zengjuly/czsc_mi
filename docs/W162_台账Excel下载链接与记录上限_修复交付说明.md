# W162 交付说明：台账 Excel 下载链接修复 + 后台记录清空/限 10

## 一、用户反馈

1. ALT 报告详情（后台任务台账）里的「Excel 下载」链接指向的依然是报告详情页，而不是 Excel 文件。
2. 清除所有后台扫描报告记录，以后限制为最多 10 个。

## 二、根因

### 问题 1：Excel 下载链接跳回详情页
台账表格「Excel下载」列由 `_excel_resolver` 决定链接：
- 它只调 `_report_path_of(jid)` 找 W98 约定的 `扫描报告_job{jid}_*.xlsx`；
- 但后台扫描（含 cron 日报、Web 后台扫描）实际落盘用的是 daily 命名 `每日股票分析报告_YYYYMMDD.xlsx`——ALT 上 `扫描报告_job*.xlsx` 数量为 **0**；
- 找不到 job 专属文件就回退到 `?scan_job=ID&at=token`，即**报告详情页本身**。

排查确认 `/reports/` 静态直链本身正常（curl 返回 200、199899 字节 xlsx），只是链接生成逻辑找错了文件名。

### 问题 2：记录过多
- 台账 `bg_task_log` 保留上限 `LOG_KEEP=200`；
- 台账展示 limit 为 20/30/50；
- 实测存量：ALT 28 条、O2 21 条、zz 16 条。

## 三、修复内容

### 代码（zz 真相源，提交 `610e813` / `9d8a6ab`，已推送 GitHub）
1. `mystery/apps/web/views/scan.py`：新增 `_daily_report_path()`——找 output 目录里 mtime 最新、排除回放的 `每日股票分析报告_*.xlsx`。
2. `mystery/apps/web/views/components.py`：`_excel_resolver` 改为
   `job 专属报告 → 最近正式日报 → 详情页（最后兜底）`；台账展示 limit 全部改为 **10**（`merged_ledger_rows` / `_render_merged_ledger` / `recent` / `_recent_jobs`）。
3. `mystery/services/bg_task_log.py`：`LOG_KEEP` **200 → 10**。
4. 新增 `tests/test_w162_report_link_and_keep.py`（9 项：日报回退、排除回放、台账直链断言、详情页兜底、LOG_KEEP=10、prune 保留 10）。

### 数据清理（三机，均先备份）
- 备份：`mystery_cache.db.bak.w162`（zz 2.58GB / O2 2.86GB / ALT 2.87GB）。
- 清空 `bg_task_log`：zz 16→0、O2 21→0、ALT 28→0。
- `scan_jobs` / `scan_results`（报告详情数据源）**未删除**，保留其独立的每类型 5 份保留机制；`LOG_KEEP=10` 会在后续新任务启动时自动裁剪台账到 10 条。

## 四、验证

| 项 | 结果 |
|---|---|
| zz 完整测试（W162/W147/W98/W77，含 streamlit Web 端到端） | 30 项全绿 |
| O2 / ALT W162 测试（含 Web 端到端） | 各 7 项全绿 |
| 三机文件 md5 | 完全一致 |
| ALT 真实库：台账 Excel 链接 | `/reports/每日股票分析报告_20261125.xlsx`（真实文件，非详情页） |
| 三机 `LOG_KEEP` | 10 |
| 三机 `bg_task_log` 行数 | 0 |
| 三机 Web HTTP | 均 200（已清 pycache 并重启加载新代码） |

## 五、用户侧确认

强刷后台任务台账页（Ctrl+F5）：
- 「Excel下载」列现在应指向真实日报文件（点击触发下载）；只有一份 Excel 都不存在时才会最后兜底到详情页。
- 台账记录已清空；后续最多保留 10 条。

## 六、备注
- 若误删需回滚，三机均有 `mystery_cache.db.bak.w162` 备份（含清空前的台账记录）。
- 「报告详情」仍可查看历史 scan_jobs（未清），其数据源与台账记录相互独立。

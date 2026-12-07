# W552 · 清除不再使用的 Python 实现 · 自测交付

> 日期：2026-12-07 21:00
> 边界：按 W525 拍板——外部数据源服务保留 Python；只清 czsc_mi 仓库内**已被 Rust 取代、生产不再调用**的 Python 实现。

## 一、调查结论（什么在用 / 什么没用）

| 位置 | 文件数 | 判定 |
|---|---|---|
| 仓库 `mystery/` 包 | 108 个 .py | **87 个在用**（4 条外部命令闭包 + 运维脚本依赖），**21 个不再使用** |
| 仓库 `tests/` | 136 个 | **112 个活测试**，**24 个死测试**（测试的是已删的 Web 实现） |
| 仓库 `scripts/` | 21 个 | 全部保留（外部源同步 / 运维 / 对拍脚本） |
| O3 运行时 `external-tools/mystery/` | 108 个 .py | 与仓库同源，同样 21 个不再使用 |
| O3 cron 直接执行的 Python | 3 个 | `sync_industry_kline.py` / `sync_tdx_industry_member.py` / `sync_hk_index_etf.py`——外部数据源，**保留** |

**4 条仍走 Python 的外部命令**：`sync`、`daily-rebuild`、`valuation-sync`、`sync-shares --from-adjustments`（W551 后 sync 也从 Rust fixture 改回 Python）。其依赖闭包 56 个模块 + 运维脚本（`feishu_notify.py` / `verify_unified_analysis.py` / `web_auth_init.py`）引用的 `analyze`/`scan`/`scan_notify`/`web/auth` 等，合计 87 个保留。

## 二、删除清单（45 个）

### 2.1 `mystery/` 包 21 个
- `apps/web/` 全套 15 个：`__init__`、`app`、`market_freshness`、`nav_cache`、`views/` 下 11 个 —— Streamlit Web 已由 Rust Web 取代（W228 纯 Rust 部署）
- `core/pinyin.py` —— Rust `pinyin.rs` 已原生（W207/W219）
- `services/cron_manager.py`、`services/feishu_file.py`、`services/scan_launcher.py`、`services/task_control.py` —— 仅被已删 Web 引用，无存活调用方
- `store/_repos/__init__.py` —— 仅 docstring，Python 3 namespace package 可省略

### 2.2 `tests/` 24 个死测试
`test_board_column`、`test_w42_web_auth`、`test_w67_remember_cookie`、`test_w75_scan_tail`、`test_w76_scan_wave3_override`、`test_w87_sector_drilldown`、`test_w88_full_scan`、`test_w90_name_link_freeze`、`test_w92_market_overview`、`test_w94_resonance_diag`、`test_w98_sync_excel`、`test_w104_pinyin_pick`、`test_w108_cron_manager`、`test_w119_job_detail_links`、`test_w147_ledger_table`、`test_w158_stock_pick`、`test_w159_slim_report_fields`、`test_w162_report_link_and_keep`、`test_w163_index_snapshot_freshness`、`test_w188_report_detail_fields`、`test_w189_sort_and_download`、`test_w190_task_control_and_rebuild`、`test_web_no_dangling_names`、`test_web_pages_smoke`

CI 仅跑 `rust-build.yml`（不跑 pytest），这 24 个测试的对象已删，属死测试。

## 三、验证（三步，全绿）

1. **隔离依赖验证**：复制 `external-tools/mystery` 到 `/tmp/w552_iso`，移走待删 21 个，强制从隔离目录 import。结果：`mystery.services.sync/daily_rebuild/valuation_sync/sync_shares/analyze/scan/scan_notify/apps.web.auth/store.db/config` 全部 import OK，**零 ImportError**。
2. **AST 全量校验**：87 个保留模块对 21 个待删模块做 Import/ImportFrom 全扫描，**零引用**。
3. **本地语法与 import**：`compileall` 全 OK；11 个关键模块 import 全 OK。

## 四、安全网

- git tag：`pre-py-cleanup-20261207`（指向 60544b6）
- tar 快照：`/tmp/w552_backup/repo_python_before_clean.tar.gz`（2.8M，mystery + tests + scripts）
- O3 运行时备份：删除前 `cp -a external-tools/mystery` 到带时间戳目录
- 回滚：任一命令失败 → `git reset --hard pre-py-cleanup-20261207` + 恢复 O3 备份

## 五、部署

1. 本地 commit → 通过 O3 推 GitHub main。
2. O3 `external-tools/mystery` 同步删同 21 个文件（不动 3 个 cron 外部源脚本、不动 mystery-runtime 数据/配置）。
3. 端到端：4 条外部命令 `--help` + 轻量真实路径、daily_feishu 健康、Web health 200。

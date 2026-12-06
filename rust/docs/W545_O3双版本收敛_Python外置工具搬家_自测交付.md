# W545 O3 双版本收敛 · Python 外置工具搬家 · 自测交付

## 一、背景与目标

用户诉求："先解决 O3 两个版本的问题，当前是哪个版本在运行服务，最新的实现同步到他上面，另一个删除。"

排查发现 O3 上存在两套代码：

| 目录 | git HEAD | 运行服务? | 定位 |
|---|---|---|---|
| `/home/ubuntu/czsc_rust_dev/rust` | `ead6c66` | ✅ Web 18620 + SQL 18610 | **当前版本，纯 Rust** |
| `/home/ubuntu/stock/czsc_mi` | `081490d`（落后 207 提交） | ❌ 不跑服务 | 遗留 Python 检出 + 生产数据/脚本 |

GitHub main 已是纯 Rust（仅 2 个 `_verify` 脚本为 .py），`czsc_mi` 仓库本地分叉、ahead 46 未推送——"两个版本"是检出时间点不同造成的假象。

## 二、关键决策链（用户三次拍板）

1. **不能全删**：Python 目录混着生产数据（watchlist/db/override）、cron 脚本、3 条外部数据源命令依赖（daily-rebuild / valuation-sync / sync-shares --from-adjustments 走 `venv/bin/czsc-mi` → `mystery` 包）。
2. **不强行 Rust 化取数**：W525 边界明确"外部数据源不切 Rust"。Rust 侧连已迁移的 `sync` 都只做编排+写库、取数调 fuyao.py 子进程——刻意设计。强行重写 3 条命令违背边界。
3. **最终方案：Python 外置工具搬家**——把 Python 包搬到仓库外的独立工具目录，数据/脚本搬到稳定运行时目录，删除 czsc_mi 仓库目录，用 symlink 兜底所有未改的硬编码引用。

## 三、执行步骤

### 0. 安全网（完整备份）
- `/home/ubuntu/stock/_backup_czsc_mi_20261206_161617/`
  - `czsc_mi_full.tar.gz` 8.4M（TAR_OK）
  - `czsc_mi_git/` 7.2M（完整 git 历史）
  - `manifest.txt` 266 文件清单
  - `crontab.bak` 28 行

### 1. 新目录结构
| 新目录 | 内容 |
|---|---|
| `/home/ubuntu/stock/external-tools/mystery/` | Python 包（108 个 .py），外部数据源适配层 |
| `/home/ubuntu/stock/mystery-runtime/{data,config,scripts,logs}/` | 生产数据 + cron 脚本 + 配置 |

### 2. 搬家（源目录起初未动）
- `cp -a mystery/` → external-tools；`cp -a data/. config/. scripts/. logs/.` → mystery-runtime
- 校验：watchlist.json / mystery_cache.db 新旧 md5 完全一致

### 3. 路径引用切换
- **venv editable finder**：`__editable___mystery_0_10_66_finder.py` 的 MAPPING/NAMESPACES 从 czsc_mi/mystery → external-tools/mystery（备份 `.bak.migrate`）
- **`.stockrc`**：6 处 czsc_mi 路径 → mystery-runtime（备份 `.bak.migrate`）
- **crontab**：12 处路径 → mystery-runtime（保留 1 处 marketdb 注释无需改）
- **symlink 兜底**：
  - `czsc_mi` → `mystery-runtime`（兜底未改的硬编码）
  - `mystery-runtime/mystery` → `external-tools/mystery`（兜底 `czsc_mi/mystery/...` 引用）

### 4. 删除旧仓库
- `czsc_mi` 原目录重命名为 `czsc_mi.old`，确认 symlink 全路径可达后 `rm -rf czsc_mi.old`
- 服务进程 env 仍指向 `/home/ubuntu/stock/czsc_mi`（现为 symlink），**无需重启**，零中断

## 四、验证结果（全绿）

| 项 | 结果 |
|---|---|
| venv import mystery（新位置 + symlink 两路径） | ✅ IMPORT_OK |
| 3 条外部源命令 `--help`（新位置） | ✅ 全部 OK |
| 包装器 daily-rebuild / valuation-sync / sync-shares --from-adjustments | ✅ 走 Python 正常 |
| mifav-sync（Rust CLI） | ✅ status=ok/no_change |
| rebuild-meta（Rust CLI 17:35） | ✅ rows=5583, updated=5583 |
| watch check（Rust CLI） | ✅ OK |
| 服务 health / root | ✅ 200 / 200 |
| watchlist API | ✅ 200 |
| 新旧数据 md5 一致性 | ✅ 三处一致 |
| old 目录无 runtime 遗漏活文件 | ✅ 0 missing |
| 删除 old 后全路径可达 + health | ✅ 200 |

## 五、最终状态

- **O3**：`czsc_rust_dev/rust`（`71de861`，含外部协作者 docs 提交）= 唯一运行版本；Python 降级为 `external-tools` 外部数据源工具；`czsc_mi` 为 symlink 兜底
- **GitHub**：main = `71de861`，纯 Rust，无需改动（本次为运维层变更，不涉及版本库代码；期间外部协作者推入一份 docs，已 fast-forward 同步）
- **本地**：`/workspace` 文档已更新
- **回滚**：`_backup_czsc_mi_20261206_161617/` 完整包 + git 历史，可秒级恢复

## 六、备注

- 服务未重启（symlink 兜底使旧 env 路径继续有效），避免任何中断窗口
- W525 蓝图批次 F 的"删除 Python 实现"在**代码层**（GitHub main）早已完成；本次完成的是**运行时层**的版本收敛
- 外部数据源（fuyao / tdx-api / Financial-API / duckdb）本体全部保留 Python/Go，符合用户既定边界

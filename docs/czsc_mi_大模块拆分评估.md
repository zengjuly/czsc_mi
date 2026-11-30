# czsc_mi 大模块拆分评估（P2-3）

> 目标：评估 `mystery/apps/web/app.py`（1370 行）与 `mystery/store/db.py`（1069 行）的
> 最小安全拆分方案，**保持公开 API 不变**，避免破坏现有调用方与测试。

## 1. 现状与依赖面

| 模块 | 行数 | 性质 | 公开 API | 外部依赖（blast radius） |
|---|---|---|---|---|
| `apps/web/app.py` | 1370 | Streamlit 前端（非 Flask） | `main()` + `view_*`/`_render_*`/`_scan_table_*` 等函数 | 5 处 import |
| `store/db.py` | 1069 | 数据访问层（SQLAlchemy） | `class MysteryDB`（37 个方法） | 20 处 import（数据中枢，风险最高） |

- `db.py` 是无状态纯数据访问层，是最适合做**非破坏性 Mixin 提取**的地方；但 20 处依赖意味着
  任何方法签名/行为变化都会放大影响，必须用 re-export 锁死 `MysteryDB` 公开接口。
- `app.py` 是 UI 聚合层，且 `apps/web/` 下已存在 `auth.py`、`nav_cache.py` 拆分雏形，
  说明项目已朝"按视图拆子模块"演进，拆分阻力较小。

## 2. 最小安全拆分方案（公开 API 零变化）

### 2.1 `db.py` → 按职责拆为 Mixin 子模块
把 `MysteryDB` 的 37 个方法按职责抽到独立文件，`db.py` 改为**继承**这些 Mixin：

```
mystery/store/
├── db.py            # class MysteryDB(KlineRepoMixin, ShareRepoMixin,
│                   #                  ScanRepoMixin, AnalysisRepoMixin, MetaRepoMixin)
│                   #   公开方法签名/行为 100% 不变
├── _repos/
│   ├── kline_repo.py     # K线读写（get_kline / upsert_kline ...）
│   ├── share_repo.py     # 流通股本快照
│   ├── scan_repo.py      # scan_jobs / scan_results
│   ├── analysis_repo.py  # analysis_results / patterns
│   └── meta_repo.py      # data_fingerprint / 行业名 / 财务（只读）
```

调用方 `from ..store.db import MysteryDB; MysteryDB().xxx()` 完全不变——这是**非破坏性**重构。

### 2.2 `app.py` → 视图拆子模块
把 `view_*` / `_render_*` / `_scan_table_*` / 标签函数按视图拆出：

```
mystery/apps/web/
├── app.py          # 仅留 main() + 路由分发 + `from .views.x import *` 再导出
├── views/
│   ├── stock.py    # view_stock / render_stock / _add_watchlist_widget ...
│   ├── scan.py     # view_scan / _scan_table_data / _render_scan_table / _enrich_scan_rows ...
│   ├── sector.py   # view_sector / view_sector_strength / _sector_*
│   ├── system.py   # view_system / view_true_resonance / _clear_subview
│   └── components.py  # _turn_tags / _sig_flag / _fmt / _plot_cache 等通用件
```

`app.py` 末尾用 `from .views.stock import *` 等把函数名重新导出，`main()` 引用的函数名可见性不变。
注意 Streamlit 的 `st` 已在 `app.py` 顶层初始化，子模块 import 时 `st` 已就绪，无会话状态问题。

## 3. 保障与验证

拆分完成后必须保证以下测试仍全绿（已存在，正好当回归护栏）：

- 数据层：`tests/test_store_upsert.py`、`tests/test_analysis_cache.py`、`tests/test_w46_code_format_unify.py`
- Web：`tests/test_web_pages_smoke.py`、`tests/test_w42_web_auth.py`、`tests/test_board_column.py`
- 增量：可在 `_repos` 拆完后补 `tests/test_db_repo_split.py` 锁定 `MysteryDB` 公开方法计数与签名。

## 4. 建议执行顺序

1. **先做 `db.py`**：纯数据层、无 UI 副作用，Mixin re-export 风险最低，且能立刻降低单文件体量。
2. **后做 `app.py`**：UI 聚合层，需 Streamlit 会话状态验证，建议补 `test_web_pages_smoke` 覆盖各视图后再切。

## 5. 决策点

此拆分为**破坏性重构**（即便保持 API 不变，也涉及 import 结构重组）。按"先评估、再确认范围"
的任务设定，以及最初"要安全的"要求，是否执行实际拆分、拆到什么粒度，需你确认。

- **方案 A（推荐）**：暂不拆分，仅保留本评估报告。当前无迫切性能/维护痛点，且改动面大。
- **方案 B**：仅执行 `db.py` 的安全 Mixin 提取（非破坏性，公开 API 不变，风险可控）。
- **方案 C**：`db.py` + `app.py` 完整拆分（按 §2 方案，补充测试并跑全量回归）。

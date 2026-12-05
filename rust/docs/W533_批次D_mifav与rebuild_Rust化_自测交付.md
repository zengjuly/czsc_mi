# W533 批次 D · mifav-sync + rebuild Rust 化 · 自测交付

## 一、交付内容

| 项 | 内容 |
|---|---|
| 新增文件 | `native_mifav.rs`（~420 行，5 单测）、`native_rebuild.rs`（~190 行，3 单测） |
| 修改文件 | `main.rs`（注册 2 个 mod + CLI 分发 + `launch_rebuild` 切 Rust 入口） |
| 入口 | `mystery-server --cli mifav-sync [--config] [--dry-run] [--instance] [--json]`<br>`mystery-server --cli rebuild --target X [--days] [--limit] [--skip-dividend] [--no-force]`<br>`mystery-server --cli rebuild-targets` |
| 对应 Python | `mifav_sync.py`（310 行）、`data_rebuild.py`（158 行） |

## 二、实现要点（Rust ↔ Python 同构）

### 2.1 native_mifav（配置驱动的 mi_fav 同步）

1. **`${VAR}` / `${VAR:-default}` 展开**：手写扫描器递归展开 dict/list/str，对齐 `_ENV_RE`。
2. **配置解析**：生产用极简 YAML 子集解析（固定结构 `repo` 块 + `items` 数组）；对拍用 JSON 配置（JSON 是 YAML 1.2 子集，Python `yaml.safe_load` 与 Rust `serde_json` 同构）。
3. **`resolve_items`**：按 `only` 白名单（字符串/数组）+ `src/dst` 非空过滤，输出 `{src,dst,optional}`——纯函数，单测覆盖。
4. **git 编排**：`clone`（带 token 的 auth URL，clone 后 remote 改回干净 URL）→ `checkout .` + `clean -fd` 清残留 → `pull --rebase` → 逐项 `_same_file` 比对 → 有差异才 `add -- <changed>` + `commit`（mi-fav-bot）+ `push`（3 次重试，失败 pull --rebase）。
5. **跨进程互斥**：`flock(2)` via `extern "C"`（零依赖），`/tmp/mifav_sync_{instance}.lock`，对齐 Python `fcntl.flock LOCK_EX/UN`。
6. **`--json`**：无论成功失败都输出结构化结果（对齐 Python `--json` 调试语义）；非 `--json` 失败走 stderr + exit 1（cron 语义）。
7. **错误文本对齐**：缺失文件列表用 Python `str(list)` 的单引号 repr（`['a', 'b']`），非 Rust Debug 双引号。

### 2.2 native_rebuild（8 类重建编排层）

- **薄编排**：不重复实现业务，target 白名单 + 参数透传 + 调用已 Rust 化能力：
  - `indexes` → `native_sync::sync-major-indexes`（force）
  - `sectors` → `native_sync::sector-sync-kline`
  - `daily/weekly/monthly` → `native_sync::sync`
  - `min30` → `native_minute_macd::rebuild` + `rebuild-60m`（顺序一致）
  - `stocks`（ths tickers-list）/ `financial`（Financial-API）→ 外部数据源，本模块不实现本体，返回 `external:true` 占位
- **异常隔离**：任一 target 失败转 `ok:false` 不抛出；外层统一补 `target` + `elapsed` 字段。
- **元数据**：8 类 target 的 label/desc/slow/after_close 与 Python `REBUILD_TARGETS` 完全一致（单测验证顺序）。

### 2.3 launch_rebuild 残留调用切 Rust

`main.rs` 的 `launch_rebuild`（Web 数据维护页触发重建）原来 systemd-run 拉起 `czsc-mi rebuild --target X`（Python venv CLI），现改为拉起**本 Rust 二进制**：
- 默认 `std::env::current_exe()`（即当前 `mystery-server`），`MYSTERY_NATIVE_CLI` 可覆盖；
- 命令变为 `exec <native> --cli rebuild --target X --bg-task-id id`；
- 环境变量透传（`MYSTERY_DB_PATH` / `MYSTERY_SQL_API` / `XDG_RUNTIME_DIR` 等）保持不变。

## 三、对拍验证（零差异）

对拍全程用隔离环境（本地 bare git repo + 临时 DB），未碰生产库和真实 mi_fav 仓库。

### 3.1 mifav-sync（4 场景 × Python/Rust）

每场景建独立 bare origin（预置 seed commit）+ JSON 配置 + 源文件，Python 直接调 `sync_to_repo`、Rust 走 `--cli mifav-sync --json`，对比 `{ok,status,changed,error}` + 最终 bare repo 文件树：

| 场景 | status | 结果 |
|---|---|---|
| `dry_run` | dry_run | ✅ 结构化输出 + 文件树一致（仓库未写入） |
| `push` | pushed | ✅ 结构化输出 + 文件树一致（两文件已提交） |
| `no_change` | pushed | ✅ 结构化输出 + 文件树一致 |
| `missing` | error | ✅ 错误文本（含单引号 repr）一致 |

### 3.2 rebuild（编排层）

| 场景 | 方法 | 结果 |
|---|---|---|
| `rebuild --target min30 --limit 60` | Python `run_rebuild` vs Rust CLI（同批 C fixture） | ✅ ok/target/min30/min60 结构逐字段一致 |
| `rebuild --target bogus` | 无效 target 异常隔离 | ✅ `未知重建目标：'bogus'` 一致 |
| `rebuild-targets` | 8 类元数据 | ✅ target/label/desc/slow/after_close 全一致 |

> note 字段为展示文本（Python dict repr vs Rust JSON 键序/空格不同），对拍时校验非空，真实数据由 `min30`/`min60` 结构字段覆盖。

### 3.3 单测

104 passed（原 96 + 新增 8：expand/resolve_items/auth_url/yaml 解析/same_file + targets 元数据/无效 target/白名单）。

## 四、关键差异记录

1. **`--json` 结构化输出**：Python CLI 失败时只往 stderr 打 error 并返回 1；Rust 增加 `--json` 开关让失败也输出完整 result 到 stdout（调试/对拍用），非 `--json` 保持原 cron 语义。
2. **配置解析零依赖**：不引入 serde_yaml 重依赖，生产用固定结构的 YAML 子集解析器；对拍用 JSON（YAML 子集）保证两边解析同构。
3. **外部源边界**：`stocks`（ths tickers-list）与 `financial`（Financial-API）属外部数据源，本模块不实现本体，返回 `external:true` 占位——符合"外部数据源不切 Rust"约定。
4. **flock vs fcntl**：Rust 用 `extern "C" flock(2)` 而非第三方 crate，零新增依赖。

## 五、批次 D 完成度与剩余

批次 D（mifav-sync + rebuild 8 类 + launch_rebuild 残留）**已完成**。
剩余批次：E（feishu_notify 日报通知 + cron 编排 11 个 shell 全切 `--cli`）、F（删除 czsc_mi Python 实现 + 归档）。

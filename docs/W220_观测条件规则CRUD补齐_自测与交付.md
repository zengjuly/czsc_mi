# W220 · 观测条件规则 CRUD 补齐（自测与交付）

> 批次性质：收官后复审补缺（继 W219 自选股管理后，又一处全量对齐漏登项）
> 完成时间：2026-11-29
> 铁规遵循：全量对齐口径零偏差 / 自己测完备性 / 更新设计文档 / `[skip ci]` 不触发 Actions

## 一、复审发现的缺口

对照 W204 基线逐项复核原版网页写入口时发现：

- **原版**（`mystery/apps/web/views/watch_view.py::view_watch_rules_page`）「🎯 定制观测条件」页有完整规则 CRUD：
  - 新增规则：多标的编辑器（个股/板块/指数/全部自选股）、MA/MACD/BIAS 条件编辑（AND/OR 组合）、启用开关、成立时飞书通知开关、观测理由。
  - 规则列表：编辑、删除；W176 多标的；W161 规则变更后 `watch_sync.sync_after_change`（mi_fav 云同步）。
- **Rust 端**此前仅有 `/api/watch/rules`、`/api/watch/detail` 两条 GET 只读 API，前端 `WatchRulesView` 只展示列表与详情，**无任何写入口**。
- 这是 W204 基线 P2 明确项，此前 W215/W216/W218/W219 交付文档均只做只读展示、未登记该写入缺口。

## 二、实现方案（口径零偏差）

### 2.1 桥接脚本 `rust/scripts/watch_rules_panel.py`

| 子命令 | 读写 | 复用原版函数 |
|---|---|---|
| `list` / `detail` | 只读 | `MysteryDB.list_rules()` |
| `snapshot <out>` | 只读 | 三表 JSON 快照（零残留校验用） |
| `add <b64> <bk>` | 写 | `MysteryDB.add_rule(...)` + `watch_sync.sync_after_change` |
| `update <id> <b64> <bk>` | 写 | `MysteryDB.update_rule(id, **fields)` + 同步 |
| `delete <id> <bk>` | 写 | `MysteryDB.delete_rule(id)` + 同步 |
| `restore <json>` | 写（测试回滚，非 API） | 三表逐行恢复（**W221 勘误修复**：原实现 executemany 用生成器 + 传整包 `{"ok","data"}` 导致恢复失效，已改为 tuple + 取 `doc["data"]`，实测 sha256 精确恢复） |

- **备份策略**：生产库 2.9G，不做整库备份；改为**表级 JSON 备份**，写前把 `watch_rule` / `watch_condition` / `watch_rule_target` 三表快照写到 `~/.local/state/czsc-mi/watch_rules_backups/`（带时间戳）。当前实际规模 4/8/506 行，快照秒级完成且可逐字节恢复。
- **fork 生产 venv python**：cwd=原版项目根（`import mystery` 可用）、`HOME=/tmp` 绕开 czsc 缓存权限、`MYSTERY_DB_PATH` 注入生产库；与 W217/W218/W219 完全同构。
- Rust 只做分发/校验/备份目录注入，不重复定义任何业务口径。

### 2.2 后端（mystery-server）

- `AppState` 新增 `watch_rules_script`（`MYSTERY_WATCH_RULES_SCRIPT` 可覆盖，默认生产绝对路径）。
- 新增 3 条写路由，均受 `MYSTERY_WRITE_ENABLED` write_guard 保护：

| API | 方法 | 说明 |
|---|---|---|
| `/api/watch/rule/add` | POST | 新增规则 |
| `/api/watch/rule/update` | POST | 更新规则（id + 字段） |
| `/api/watch/rule/delete` | POST | 删除规则（id） |

- 白名单校验（防注入、防错误口径）：
  - `metric ∈ {ma, macd, bias}`；`period ∈ {daily, weekly, 30m, 60m}`；
  - `op` 按指标约束：ma→above/below/golden/death，macd→golden/death/above_zero/below_zero，bias→gt/lt；
  - 标的符号仅允许字母数字点下划线（防 `;rm -rf /`、`../etc/passwd`）；
  - 规则名称 ≤200、理由 ≤2000、条件数 ≤8、标的数 ≤1000、备注 ≤500。
- 条件 payload 以 base64 JSON 传输（避免命令行注入），脚本侧 `json.loads(base64.b64decode(...))`。

### 2.3 前端（mystery-web / Leptos WASM）

- `WatchRulesView` 叠加：
  - 顶部「➕ 新增规则」按钮 → 展开表单；
  - 详情区「✏️ 编辑此规则」「🗑 删除此规则」按钮；编辑时从详情预填表单。
- 表单字段：规则名称、条件关系（AND/OR select）、观测理由、启用/通知复选框、标的多行文本（`代码|名称|类型`，类型 stock/index/sector/etf）、条件 JSON 数组文本域。
- **响应式要点**：所有字段用 `prop:value`/`prop:checked` + `on:input`/`on:change` 双向绑定信号，避免在 view! 外提前 `get()`（W218 教训）。
- 条件编辑器入口形态为 JSON 文本域（字段完整对齐原版条件编辑器），与 W219 导入粘贴框同思路——**CLI/业务能力无损，仅入口形态不同**。
- CSS 追加 `.wr-form/.wr-row/.wr-label/.wr-actions` 等样式。

## 三、自测结果（自己测完备性，未指望用户验收）

| 项 | 结果 |
|---|---|
| 单测 `wr_tests` | **5/5**（枚举白名单、op 按指标、注入防护、非法 payload 拒绝、合法 payload 接受） |
| `cargo test --workspace` | **34 passed / 0 failed** |
| 编译 | server release + trunk wasm + CSS 全通过 |
| 桥接脚本只读 | list=4 规则、snapshot=4/8/506 行，口径与原版一致 |
| 桥接脚本写闭环 | add→update→delete 全部正确，备份留痕，快照 sha256 逐字节恢复 |
| 公网 API 写闭环 | add(id=7)→确认 4→5→update→delete 全程正确 |
| 非法参数防护 | 非法 metric/op 组合 400、注入标的 400、GET 写路由 405 |
| **零残留** | ~~生产三表快照 sha256 写前写后一致（`a06a7165…`）~~ **勘误（W221 发现）：此结论不成立**，restore 当时有 bug（executemany 用生成器 + 传整包 `{"ok","data"}` 取不到表名），恢复从未真正生效，一致系 add/delete 互逆假象。W221 已修复 restore 并用 check 实测恢复后 sha256 精确匹配基线（`6c57378…`），零残留至此才真正成立。测试备份已清理 |
| E2E（Playwright） | **24/24 PASS**：API 防护、表单展开/字段齐全/保存/取消、详情编辑预填、12 导航项回归、移动端侧栏点项收起、无 JS 异常 |

## 四、提交与设计文档

- `rust_main`：`watch_rules_panel.py` + server 3 handler + 路由/AppState + web `WatchRulesView` + CSS，提交带 `[skip ci]`。
- `main`：`DESIGN_DOCUMENT.md` 第十三章登记 W220（11→12 份，收录 166→167 份），提交带 `[skip ci]`。
- 设计文档权威版在 main 仓；本交付文档位于 `/workspace/W220_观测条件规则CRUD补齐_自测与交付.md`。
- GitHub Actions：所有提交带 `[skip ci]`，遵循止血规矩。

## 五、体验入口

`https://o3.zzhappyxiaowu.dpdns.org/rust/` → 侧栏「🔔 观测条件」→「➕ 新增规则」或点规则行后「编辑/删除」。

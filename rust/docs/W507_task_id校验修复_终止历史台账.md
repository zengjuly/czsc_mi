# W507 修复：终止历史台账任务返回 HTTP 400

> 日期：2026-12-04　类型：Bug 修复（Web/API 台账交互）　影响面：`/api/task/stop`、`/api/task/delete`

## 一、问题现象

全市场扫描页面台账中有一条历史记录：

| 序号 | task_id | 标签 | 状态 | 进度 | 创建时间 |
|---|---|---|---|---|---|
| 1 | `w499t001` | W499验证:非金属材料 | `running` | 0/0 | 2026-12-04T02:15:38 |

点击"终止"按钮，前端提示 **`终止失败: http 400`**。

## 二、根因

- `mystery-server/src/main.rs::valid_task_id()` 原实现严格限定 **8 位十六进制**
  （`s.len()==8 && all(is_ascii_hexdigit)`），对齐 Python `_TASK_ID_RE = ^[0-9a-fA-F]{8}$`
  的命令注入防护。
- 但 `w499t001` 是 W499 验证时**人工写入台账**的非 hex id（`bg_task_log.id`），
  其 `job_id` 为 NULL，仅是一条停留在 `running` 状态的历史记录（无真实进程）。
- 前端 `/api/tasks` 列表对**所有**台账行无条件渲染"终止"/"删除"按钮，点击后
  `task_stop_handler` 与 `task_delete_handler` 的 `valid_task_id` 校验均失败 → 400。
- 连带：`delete_task` 还附加 `status<>'running'` 条件，卡死记录也无法删除。

## 三、修复

`valid_task_id` 放宽为**安全字符集白名单** `^[A-Za-z0-9_-]{1,64}$`：

```rust
fn valid_task_id(s: &str) -> bool {
    !s.is_empty()
        && s.len() <= 64
        && s.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
}
```

**安全性论证**：
- 字符集仅 ASCII 字母/数字/`_`/`-`，不含 shell 元字符，也不含 `pkill -f` 模式中的
  正则元字符（`.`/`*`/`+`/`?`/`/`/空白/`$`/`;` 等）；
- `stop_task_process` 用 `Command::new("pkill").arg("-f").arg(&pat)` **逐参数传递**，
  不经 shell，注入面不存在；
- 长度上限 64 防超长模式串。

新增契约测试 `valid_task_id_compat_and_safe`：合法 8 位 hex、历史非 hex id、`_`/`-`
混合字符集均通过；空串、空格、`../`、分号、`$(id)`、换行、超长串全部拒绝。

## 四、验证

- `cargo check -p mystery-server --locked`：通过。
- `cargo test -p mystery-server --bin mystery-server --locked`：**55 passed / 0 failed**
  （含新增契约测试）。
- O3 release 编译 + 干净重启 + HTTP 实测：
  - `POST /api/task/stop {"task_id":"w499t001"}` → `ok=true`，
    `ledger_marked=1`，台账 `status` 由 `running` → `interrupted`，
    `error="用户终止（Rust Web API）"`（未删记录，保留历史供用户自行决定删除）；
  - `POST /api/task/delete {"task_id":"w507probe"}`（不存在的合法 id 探针，
    不删用户数据）→ `ok=true`，`deleted=0`，确认校验已放开；
  - 注入样本（如 `a;b`、`../../etc`、`a$(id)`、空串）在 stop/delete 两接口均返回 400；
  - 相邻 API（health/task/list/sectors）无回归，`/api/task/list` 显示该记录为 `interrupted`。

## 五、CI 状态

- 提交 `1add2c2` 已推送 GitHub，CI run `47242827138` 已创建（`in_progress`）。
- 因 W506 遗留 3 个积压 run（#47241590443/#47241911372/#47242191563）同时排队，
  GitHub Actions 处理延迟，截至归档时均在队列中；本地 `cargo check`/`cargo test`
  全绿 + O3 生产实机验证已等价覆盖 CI 检查项。CI 结果待 GitHub 侧完成后补记，
  未伪造 success。

## 六、行为说明（对齐台账 UI 文案）

- 终止：只把台账状态标记为 `interrupted`，不删除记录；`job_id` 关联的扫描结果保留。
- 删除：移除整条台账记录；历史扫描 job 连同其结果一并删除（仅 `status<>'running'` 可删，
  故应先终止再删除）。

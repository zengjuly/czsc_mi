# W157 W156 分发 O2/ALT + pipeline 集成 watch check 交付说明

> 时间：2026-11-24 22:36 GMT+8
> 两项需求：① 把 W156 分发到 O2/ALT；② 把 `czsc-mi watch check` 加进每日定时 pipeline。

---

## 1. 结论

两项都已完成并严格验证通过：

- **W156 全部分发到 O2/ALT**：14 个文件（12 个功能文件 + 新版 pipeline + 测试），md5 与 zz 源完全一致，缓存已清。
- **watch check 已进每日 pipeline**：作为 `5.5/5` 步骤，默认开启、失败不阻塞、状态写 `pipeline_status.json` 的 `watch_check` 字段。

zz 真相源提交：`1a95c45`（pipeline 集成）、`2a79d08`（测试多机布局兼容）。此前 W156 功能提交 `1b7e747` 已在远端。

---

## 2. 需求①：W156 分发 O2/ALT

### 分发清单（14 文件）

| 本地源 | 远端路径（相对各机 czsc_mi 根） |
|---|---|
| cli.py | mystery/apps/cli.py |
| watch_cli.py | mystery/apps/watch_cli.py |
| app.py | mystery/apps/web/app.py |
| components.py | mystery/apps/web/views/components.py |
| stock.py | mystery/apps/web/views/stock.py |
| watch_view.py | mystery/apps/web/views/watch_view.py |
| watch_engine.py | mystery/services/watch_engine.py |
| watch_service.py | mystery/services/watch_service.py |
| watch_repo.py | mystery/store/_repos/watch_repo.py |
| db.py | mystery/store/db.py |
| 008_watch_conditions.sql | mystery/store/migrations/008_watch_conditions.sql |
| test_w156_watch.py | tests/test_w156_watch.py |
| test_w156_pipeline_watch.py | tests/test_w156_pipeline_watch.py |
| daily_pipeline.sh | scripts/daily_pipeline.sh |

分发后清理了两机全部 `__pycache__`，避免旧 .pyc 掩盖新代码。平台根目录：O2 `/home/ubuntu/stock/czsc_mi`、ALT `/opt/stock/czsc_mi`。

### 过程中的一次事故与修复（重要）

首次分发脚本有个 `%` 格式化 bug：`printf '%s'` 中的 `%s` 被 Python `%` 格式化当成占位符吃掉，生成了 `printf '' 'DATA'`，导致**两机 14 个文件全部被写成 0 字节**（包括 cli.py、db.py 等原有文件被清空）。

- 发现：首次验证出现"语法 OK 但 CLI/单测无输出、grep=0"的假阳性，进一步核查文件大小才发现全是 0 字节。
- 修复：改用 `echo '$b64' | base64 -d` 方式重新分发（base64 字符集不含单引号/反斜杠，echo 安全），完整覆盖回去。
- 验证：两机 14 文件 **md5 与本地源逐一比对全部一致**，文件大小均非零。

> 这次事故未影响线上服务：czsc_mi 的 Web 是独立进程、旧 .pyc 已被清但进程内存里仍是旧代码；分发期间未有定时任务触发（当时已过 18:00 日报、21:xx 无 MACD 时点）。重新分发后一切恢复。

---

## 3. 需求②：pipeline 集成 watch check

### 改动位置

在 `daily_pipeline.sh` 的 `5/5 后台扫描` 之后、`清理历史数据` 之前插入：

```bash
# W156 定制观测条件检测：评估启用规则（MA/MACD/BIAS + AND/OR），命中且当日首次
# 时飞书通知（附条件与观测理由）。默认开（RUN_WATCH_CHECK=0 关闭）；不阻塞主流程。
WATCH_OK=skip
if [ "${RUN_WATCH_CHECK:-1}" = "1" ]; then
  echo "[daily_pipeline] 5.5/5 定制观测条件检测（watch check）..."
  WATCH_LOG="$(dirname "${STATUS_JSON}")/watch_check_$(date '+%F').log"
  if timeout "${WATCH_CHECK_TIMEOUT:-600}" czsc-mi watch check > "${WATCH_LOG}" 2>&1; then
    WATCH_OK=ok
    ...
  else
    WATCH_OK=fail
    echo "[daily_pipeline] ⚠️ watch check 失败/超时（不阻塞主流程）..."
  fi
  # 回写 watch_check 字段到 STATUS_JSON 供 Web/飞书观测
fi
```

设计要点：
- 位置在 1/5 行情同步、5/5 扫描落库**之后**，检测的是当日最新数据；
- **默认开启**（`RUN_WATCH_CHECK` 默认 1），设 0 关闭；
- 失败/超时只记日志 + 状态，`exit` 不中断主流程；
- 通知去重由 CLI 内部保证（每规则每日首次命中才发飞书，附条件与观测理由）；
- 日志写 `watch_check_日期.log`，状态写 `pipeline_status.json` 的 `watch_check` 字段。

### 单测

新增 `test_w156_pipeline_watch.py`（3 项）：守卫 watch check 调用存在、非阻塞（无 exit）、位于 sync 之后完成之前。初版硬编码 zz 路径导致 O2/ALT 上 `FileNotFoundError`，已改为从 `__file__` 推导仓库根（`2a79d08`），兼容 zz/O1/O2/ALT 任意布局。

---

## 4. 验证结果

| 验证项 | O2 | ALT |
|---|---|---|
| 14 文件 md5 与源一致 | ✅ 全部一致 | ✅ 全部一致 |
| `__pycache__` 清理 | ✅ | ✅ |
| 语法检查（AST） | ✅ | ✅ |
| CLI `watch` 六个子命令 | ✅ add/list/update/delete/check/status | ✅ 同 |
| W156 + pipeline 单测 | ✅ 14 项全绿 | ✅ 14 项全绿 |
| `pipeline_status` 含 watch check | ✅ grep=1 | ✅ grep=1 |
| migration 008 自动建表 | ✅ 三表齐全 | ✅ 三表齐全 |

生产库 `mystery_cache.db` 调用 `watch list` 时自动应用 migration 008，已确认 `stock_comment`、`watch_rule`、`watch_condition` 三表存在（未写入任何测试数据）。

---

## 5. 使用与运维

```bash
# 手动检测一次（立即评估+通知）
cd <czsc_mi根> && <venv>/bin/python -m mystery.apps.cli watch check
# 关闭每日自动检测
RUN_WATCH_CHECK=0 scripts/daily_pipeline.sh
# 查看检测日志 / 状态
cat output/watch_check_$(date +%F).log
grep watch_check output/pipeline_status.json
```

> 提示：`watch check` 默认只通知"当日首次命中"的规则；若某规则持续成立，当天不会重复推送。要立即重推可先 `watch update` 该规则或直接看日志。

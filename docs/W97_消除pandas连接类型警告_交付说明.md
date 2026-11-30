# W97 · 消除 `pandas.read_sql_query` 连接类型 UserWarning

**版本**：v0.10.54 ｜ **提交**：`bbf6669`（已推送 `origin/main`，本地领先 0）
**触发**：用户贴出 `mystery/store/_repos/kline_repo.py:71` 的 UserWarning
**性质**：纯日志噪音修复，查询语义、数据结果、连接复用零变化

---

## 一、现象与根因

```
kline_repo.py:71: UserWarning: pandas only supports SQLAlchemy connectable
(engine/connection) or database string URI or sqlite3 DBAPI2 connection.
Other DBAPI2 objects are not tested. Please consider using SQLAlchemy.
  df = pd.read_sql_query(sql, conn, params=params)
```

这不是 SQL 或数据错误，而是**连接对象的类型不被 pandas 认可**：

- W61 起 `BaseRepoMixin._connect()` 为线程级连接复用，返回 `_ConnWrapper`——一个用 `__getattr__` 转发属性、`close()` 为 no-op 的**代理类**，并非 `sqlite3.Connection` 子类；
- pandas 3.0.5 的 `read_sql_query` 只把 SQLAlchemy connectable / URI / 原生 `sqlite3.Connection` 视为受支持连接，其余 DBAPI2 对象每次调用都抛一条 UserWarning；
- 全市场回放逐票读 K 线（5582 只）+ 板块读 `sector_kline`，日志被刷数千行（W95 回放日志 7761 行主要是它），掩盖真正的信息。

全项目只有 **2 处** `pd.read_sql_query`：`kline_repo.load_kline`、`sector_repo.get_sector_kline`。

> 补充：警告本身不影响结果——`_ConnWrapper` 能完整转发 `cursor()`、`execute()`、`description`，功能一直是正常的。但它让 pandas 走的是「未测试」路径，且噪音成本很高。

---

## 二、修复方案

在 `_base.py` 增加纯函数 `unwrap_sqlite(conn)`：取出代理底层的真实 `sqlite3.Connection`；非代理连接（原生连接、测试用 FakeDB 等）**原样返回**。两处 `read_sql_query` 改传它的返回值。

| 文件 | 改动 |
|---|---|
| `mystery/store/_repos/_base.py` | 新增 `unwrap_sqlite()`（19 行，含 docstring） |
| `mystery/store/_repos/kline_repo.py` | import + 1 行调用 |
| `mystery/store/_repos/sector_repo.py` | import + 1 行调用 |
| `tests/test_w97_sqlite_conn.py` | 新增专项 9 例 |

合计 **3 files changed, +23/-4**，实质逻辑仅 5 行。

**为什么不选其它方案**

| 方案 | 未采用原因 |
|---|---|
| `warnings.filterwarnings` 全局屏蔽 | 只藏症状，且会掩盖未来真正的连接不兼容 |
| 改接 SQLAlchemy engine | 引入新依赖，事务/WAL/锁行为与现有 sqlite3 短连接不同，风险高 |
| 手写 `execute + fetchall + DataFrame` | 需自行处理 dtype 推断与空表，容易引入隐性差异 |
| 让 `_ConnWrapper` 继承 `sqlite3.Connection` | C 扩展类型的方法不走 `__getattr__`，代理语义会被破坏 |

**保持不变的契约**：`_connect()` 的线程复用、`close()` no-op、事务语义、WAL 并发、SQL 文本、列名与列顺序、dtype、以及 W95/③ 的 `end_date` as-of 截断。pandas 不会关闭外部传入的连接，已实测复用仍存活。

---

## 三、验证结果

### 真实生产库对拍（`/home/ai/ai_runner/stock/data/db/mystery_cache.db`，2.5G）

| 项 | 结果 |
|---|---|
| 抽样 | 200 只个股 + 5 个板块 |
| A 旧路径（直接传代理） | **200 条** connectable 警告 |
| B 新路径（`load_kline` / `get_sector_kline`） | **0 条** |
| 默认 warnings 过滤下 | **0 条** |
| A vs B DataFrame 差异 | **0 票**（values / dtypes / 列顺序全同） |
| 板块全量 / as-of 截断 | 5/5、5/5 非空，均 0 警告 |
| 连接复用 | 仍存活，`stock_kline_data` 10,165,607 行可读 |
| 结论 | `W97_VERIFY_OK`，`VERIFY_EXIT=0` |

### 测试与生产

| 检查 | 结果 |
|---|---|
| W97 专项 | **9 passed** |
| 全量非集成回归 | `PYTEST_EXIT=0`，warnings summary 中 connectable 警告 **0 条** |
| 集成冒烟 | `13 passed / 6 skipped`，exit 0 |
| 真实 CLI 态 stderr（50 票读 K 线，不捕获 warnings） | **0 行**，connectable 警告 0 条 |
| Web 重启 | `active`；`/healthz` 首次即 `200`；`/`、`/system`、`/scan` 均 200 |
| journal | 无 error / traceback / exception / UserWarning |
| Web 空载 RSS | 68 MB；系统 used 929 MB、available 2899 MB |

专项测试覆盖：代理/原生/异构对象的 unwrap 行为、警告归零、结果等价、连接复用存活、`load_kline` 零回归、`get_sector_kline` 全量与 as-of 截断路径。

---

## 四、边界与回滚

- 修复只影响 **读路径的连接对象类型**，不改任何 SQL、写入、扫描信号或口径。正式扫描、Web、日报、Excel 导出全部零回归。
- `unwrap_sqlite` 用 `isinstance(real, sqlite3.Connection)` 做保险，同名 `_real` 但不是连接时原样返回，向后兼容 FakeDB / mock。
- 回滚：`git revert bbf6669` 后重启 Web 即可；或把两处调用改回 `conn`，`_base.py` 的新函数无副作用可保留。
- 之前的 W95 回放日志 `/tmp/w95_replay_0114.log` 仍保留旧警告，属历史文件，未做清理（不影响功能）。下次全量回放日志将不再刷屏。

---

## 五、与「服务器失联」问题的关系

这条警告**不是**全量回放时 SSH 失联的根因（根因是内存打满 + swap thrash，见 W95 交付说明），但刷屏数千行会放大日志 I/O 并掩盖异常。W96 已完成 Streamlit 瘦身与 Hermes 下线，本轮再清掉日志噪音，回放的可观测性恢复正常。

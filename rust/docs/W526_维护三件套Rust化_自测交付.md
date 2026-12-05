# W526 维护三件套 Rust 化 · 自测交付

## 一、目标与边界
用户 2026-12-05 拍板：**外部数据源服务（tdx-api 容器、Financial-API/marketdb/fuyao）不切 Rust，只切 czsc_mi 仓库内的 Python 实现**。W525 蓝图把仓库内 Python 分 6 批，本轮交付**批次 A：纯本地三件套**。

## 二、实现
新增 `crates/mystery-server/src/native_maintain.rs`（ rusqlite 直连，DB 路径来自 `MYSTERY_DB_PATH`）：

| 命令 | Python 源 | Rust 实现 | 说明 |
|---|---|---|---|
| `audit` | `store/audit.py::audit_kline` | `native_maintain::audit()` | 只读 SQL：重复主键/空收盘/OHLC/量额缺失/日期跳空/换手缺失 |
| `cleanup` | `services/retention.py::run_cleanup` | `native_maintain::cleanup()` | dry-run/apply + 单事务 + 四类清理 + 阈值 VACUUM |
| `sync-turnover` | `services/sync_turnover.py` | `native_maintain::sync_turnover()` | 股本快照派生 + 策略A当日 + 策略B回填 + 近端≤5日ffill + QA 覆盖率 |

`main.rs` 注册统一分发入口：
```
mystery-server --cli <audit|cleanup|sync-turnover> [args...]
```
输出与 Python 同构的单行 JSON；退出码 0 成功 / 非 0 失败，cron 判定不误判。

## 三、对拍验证（合成 fixture DB，权威 schema 由 MysteryDB 初始化）
| 命令 | 对拍方式 | 结果 |
|---|---|---|
| audit | JSON 逐字段 diff | ✅ 完全一致 |
| cleanup dry-run | JSON 逐字段 diff | ✅ 完全一致 |
| sync-turnover | 执行后 DB 状态 + QA 输出逐字段 | ✅ 完全一致（null_rows=2/calc_float=2/ffill=4，coverage/by_source 全对齐） |
| cleanup --apply | 执行后 DB 状态 | ✅ 完全一致（过期 job/结果/孤儿各 1，缓存各 1） |

对拍全程用隔离副本（`/home/ubuntu/.w526_compare/`），未污染生产库（W513 教训）。

## 四、质量门禁
- `cargo check -p mystery-server`：通过（仅存量警告）。
- `cargo test -p mystery-server`：**76 passed / 0 failed**（原 73 + 新增 3：derived_turn / to_thscode / ffill_gaps）。
- 提交：`08690bc`，已 push `origin/main`（`9ff56b5..08690bc`）。
- CI run 待回填（GitHub Actions 触发延迟）。

## 五、关键决策与坑
1. **rusqlite 0.43 API**：无 `raw_query_with`/`raw_ref_row`，统一改用 `query_map` + owned 结果 helper `q2v`；块尾临时值生命周期用局部变量承接规避 E0597。
2. **fixture schema**：手工建表缺 `symbol`/`code_name` 列导致 Python `MysteryDB()` 迁移失败、空库无效对拍。改为让 `MysteryDB()` 自身初始化权威 schema 再插数据，对拍脚本不再吞掉 gen 错误。
3. **输出结构对齐**：sync-turnover 去掉 `ok/qa` 包装，直接输出 qa 对象；补齐 coverage/turn_20_coverage/n_symbols/n_with_shares/turn_null_rows/chip_low_unknown_rate/turn_source 全部字段。
4. **纯本地优先**：批次 A 三命令均不碰外部数据源，可在生产 cron 未切换前安全对拍。

## 六、进度
- [x] 批次 A：维护三件套（本轮）
- [ ] 批次 B：取数写库类（sync/sync-shares/sector-sync-kline/估值/名称）
- [ ] 批次 C：分钟 MACD
- [ ] 批次 D：mifav + rebuild 8 类 + launch_rebuild 残留
- [ ] 批次 E：日报通知 + cron 编排全切换
- [ ] 批次 F：删除 czsc_mi Python 实现 + 归档

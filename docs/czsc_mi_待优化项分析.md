# czsc_mi 待优化项分析

> 分析对象：`/home/ai/ai_runner/stock/czsc_mi`（Ubuntu 24.04，Python 3.12 venv）
> 规模：104 个 .py 文件 / 约 20,169 行；核心包 `mystery`（adapters/core/services/store/apps）
> 分析时间：2026-11-03
> 结论先行：**W 系列优化（W3→W50，最新 v0.10.24）已基本收口，文档化 backlog 所剩无几且多为"有意不改"；当前的待优化重心在 ①刚落地的主升阶段/VAP-ATR 新功能（缺文档归档 + 1 处 pandas 弃用债）②跨模块代码卫生（日志/异常/大文件）③阈值持续标定常态化。**

---

## 一、文档化 Backlog（DESIGN_DOCUMENT 中的挂账/未动项）

W 编号是一份从 W3 到 W50 的优化/修复台账，绝大多数已完成。逐条核对其"挂账/未动"项后的真实状态：

| 挂账项 | 来源 | 当前状态 | 说明 |
|---|---|---|---|
| Web `?at=` 不绑 user/nonce | W47 | ✅ 已解（W48①） | token 升级为 `<exp>.<nonce>.<sig>` 绑用户名+nonce |
| 400 段无前缀码猜 BJ | W47 | ✅ 已解（W48②） | `normalize_symbol` 对老三板 raise ValueError 拒猜 |
| docs/006-008 旧计划口吻 | W47 | ✅ 已解（W48③） | 已加"历史存档"状态头 |
| ME/W resample 非交易日历 | W47 | ⛔ 驳回不改 | 有码为证：`market._RULE` 本就是 `W-FRI`/`ME` |
| **volume 手/股量纲入 Bar 模型** | W48 | 🟡 有意维持 | 展示层无消费方，改动波及 data_fingerprint/缓存语义，收益零 |
| **「主力资金连续流入」文案重命名** | W48 | 🟡 有意维持 | checklist 键为金标契约字面值，改名会打偏 8 项计数映射 |
| **`suffix_orphans>0` cron 硬失败** | W48 | 🟠 待观察 | 当前 QA WARN 已可见，需先观察一周误报率再落地 |

> 真正的"开放待办"仅 3 项，且 2 项是有明确理由的"不改"，1 项在观察期。文档化 backlog 不是主要矛盾。

---

## 二、最新鲜的待优化项：11/03 新功能（主升阶段识别 + VAP-ATR）

`git log` 最新提交（`39b5afd`）落地了**主升阶段识别（吸筹/洗盘/拉升/派发）+ VAP-ATR 突破回踩确认/假突破过滤**，对应新增 `mystery/core/stage.py`、`scan_signals.py`、`platform.py`。

**已做好的**：已接进 `scan / pipeline / web / report(cli/html/excel) / models`；Tests `test_stage.py` + `test_scan_signals.py` 共 30 项**全绿**。

**待优化项（重点）**：

1. **【P0】DESIGN_DOCUMENT 未补该功能的 W 条目**（文档最新只到 W50）。新功能无设计归档，后续维护与回归基线缺依据。
2. **【P0】pandas `DeprecationWarning`：`~` 作用于 bool 已弃用**（在 `test_stage.py` 触发 90 次告警）。`stage.py` 内对布尔数组用了 `~bool_array`，新版 pandas 会改变语义甚至报错 → 改为 `~int_mask` 或 `.eq(False)` 等布尔取反。这是具体、可立即修的代码债。
3. **【P1】缺端到端/集成测试**：目前仅有单测，未接入 scan 全链路集成测（对比 W42 的 integration 池做法）。
4. **【P1】新信号展示确认**：`vap_atr`/`platform` 已进 `html_report.py`/`excel_report.py`/`web/app.py`，但"主升阶段/突破质量"是否已在 Web 扫描表与详情页显性呈现，建议人工走查一遍，避免"算出来了却没展示"。

---

## 三、跨模块代码卫生（长期债，非 W-backlog）

| 信号 | 数据 | 待优化建议 |
|---|---|---|
| 日志 vs print 不统一 | **146 处 `print(`** vs 45 处 logging 模块（其中 `cli.py` 35 处、`scripts/*` 大量） | 库代码统一改走 `logging`，避免污染 stdout、无法分级；CLI/scripts 至少加 `-v` 控制 |
| `except Exception` 数量 | **193 处** | 未发现 `except: pass` 裸吞（好）；但需逐处确认 scan/sync 等**写库路径**是否都做有意义的降级/log，防止静默吞错导致脏数据 |
| 超大模块 | `apps/web/app.py` **1370 行**、`store/db.py` **1067 行**、`core/mystery_rules.py` 837、`apps/cli.py` 646、`services/scan.py` 626 | 可拆分：web 按页面/蓝图拆模块；db.py 拆 upsert/query/prune 子模块，降低认知负荷 |
| pandas 逐行遍历 | `czsc_adapter.py:369` 等处 `iterrows` / `for _, r in df.iterrows()` | 规模不大，但可向量化为 `.tolist()` + zip（项目已在 `market.py:379` 验证约 10× 提速） |
| 代码归一 | 历史上有 `codes.normalize_symbol` / `_dbcode` / `_dot` 多份分叉（W46 已收敛大部分） | 持续保证仅 `codes` 单一入口，防止再次出现双代码格式孤儿行 |

---

## 四、持续标定类（数据/阈值优化，常态化待办）

- `recalib_patterns.py` + `recalib_patterns.json`（56KB，11/02 更新）= **缺口闸门再标定**成果：缺口命中率从 100%→约 35%（`GAP_MIN_PCT=1.0` 闸门生效）。
- 这说明**信号阈值标定是持续主线**，建议把 `python recalib_patterns.py 250 7` 作为周期性复核（随数据更新重跑、对比命中率）的常态化待办，而非一次性任务。

---

## 五、优先级建议

| 优先级 | 项 | 动作 |
|---|---|---|
| **P0** | 补 DESIGN 文档（新功能 W 条目） | 把主升阶段/VAP-ATR 写进 DESIGN_DOCUMENT |
| **P0** | 修 `~bool` pandas 弃用告警（`stage.py`） | 改布尔取反写法，消除 90 次告警、防未来升级炸 |
| **P1** | 日志规范化 + 写库路径异常审计 | 统一 logging；审计 scan/sync 的 except 降级 |
| **P1** | 新功能展示走查 + 补集成测试 | 确认 Web/报告中主升阶段/突破质量已呈现 |
| **P2** | 大模块拆分、iterrows 向量化 | app.py/db.py 拆子模块；adapter 向量化 |
| **P2** | `suffix_orphans>0` cron 硬失败 | 观察一周误报率后落地 |
| **P3（有意维持）** | volume 量纲、主力资金文案、ME/W 日历 | 均有"不改"的明确理由，维持现状 |

---

## 附：验证命令（已执行）

```bash
# 登录
ssh -i /root/.ssh/id_ed25519 -p 10022 ai_runner@o1.zzhappyxiaowu.dpdns.org
cd /home/ai/ai_runner/stock/czsc_mi

# 新功能测试（venv）
/home/ai/ai_runner/venv/bin/python -m pytest tests/test_stage.py tests/test_scan_signals.py -q

# 关键扫描
grep -rnE '挂账|未动|未修' DESIGN_DOCUMENT.md
grep -rn 'iterrows' --include='*.py' .
grep -rc 'print(' --include='*.py' . | grep -v ':0' | sort -t: -k2 -rn
```

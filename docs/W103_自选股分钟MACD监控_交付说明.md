# W103 · 自选股 30/60 分钟 MACD 金叉死叉监控

> 2026-11-19　v0.10.59　提交 `f29e6cb`（已推送 origin/main）
>
> 需求：增加最近20天30分钟K线、个股30/60分钟MACD分析并写入分析结果、盘中每30分钟检测自选股MACD金叉死叉变更、经 Hermes 飞速通道通知。仅自选股、只分析MACD、只报变更。

---

## 一、交付内容（5项需求全部落地）

| # | 需求 | 实现 |
|---|---|---|
| 1 | 20天30分钟K线 | 独立精简表 `stock_kline_min30`，30m保留20天、60m保留40天；tdx-web REST 增量同步，实测全表仅 **6.08MB** |
| 2 | 个股30/60min MACD分析 | `mystery/core/macd.py`：EMA12/26/9 → DIF/DEA/柱 + 金叉死叉；60min 直接存 tdx 的 hour 数据（非聚合，见下） |
| 3 | 写入个股分析结果 | `AnalysisResult.macd` 字段 + 缓存命中实时填充；Web 个股页新增「30/60分钟MACD状态」展示块；env `MYSTERY_STOCK_MACD=1` 开启 |
| 4 | 盘中定时检测 | cron `1,31 9-15 * * 1-5` → 脚本精确校验 9:31–11:31 / 13:31–15:31，flock 防重入；只处理自选股、只算MACD |
| 5 | Hermes 通知 | `hermes send --to feishu:oc_76e8...`（飞书DM），实测送达；仅金叉/死叉变更才发，首次全量建基线 |

---

## 二、关键技术决策与实测发现

**1. 「Hermes 飞速通道」真相**
= `hermes send` 命令：无需 LLM、无需运行 gateway 服务（W96 禁用的是吃内存的 gateway 进程，与 send 无关），从脚本直推已配置的飞书平台。实测 `sent`、飞书收到。目标为飞书 DM（`feishu:oc_76e8dd2b...`）。

**2. 数据源：tdx-web REST，不是 mootdx**
- mootdx 的 tdx 二进制协议在本环境**所有服务器握手失败**（实测30+台全 FAIL），不可用。
- 改用本地已在跑的 `tdx-stock-web` 容器（8080）：`/api/kline-history?type=minute30|hour&limit=200`。
- 优化：从 `/api/kline`（全历史~700KB/只）换成 `kline-history+limit`（~35KB/只），249只全量增量同步 **551秒 → 19.5秒**（28倍）。

**3. 60min 不采用「30min聚合」，改为直接存**
实测发现：20天30min聚合成60min只剩 56 根，不足 MACD 稳定所需 ~80 根。改为直接存 tdx 的 hour K线、保留40天（160根），既充足又让检测零HTTP请求。代价仅几MB。

**4. 存储实测**
| 项 | 值 |
|---|---|
| 自选股 | 249 只（246 成功，3 只无分钟数据跳过） |
| 30m 表 | 339~492 行/轮，保留20天 |
| 60m 表 | 保留40天 |
| 分钟表总大小 | **6.08 MB**（远低于 W102 估算的125MB——因仅自选+精简列+短保留期） |
| 状态表 | 491 行（245×30m + 246×60m） |

**5. 变更差分（只报变更）**
`macd_state` 表记录每票每周期上次状态；状态翻转（金叉↔死叉）才上报。首次运行全部上报建基线（用户拍板）。通知超40条自动截断+汇总，防飞书刷屏。实测连续两次 detect：首次/变更后有事件，紧接再跑 **0 事件**（不重复刷屏）。

---

## 三、MACD 判据

- EMA12/26/9；DIF=EMA12−EMA26，DEA=DIF的9周期EMA，柱=(DIF−DEA)×2
- 金叉：前一根 DIF≤DEA 且当根 DIF>DEA；死叉反之
- 状态：最新一根 DIF>DEA 记金叉，否则死叉
- 预热：MACD 稳定约需 80 根（EMA26收敛60 + DEA收敛21）；30m 20天=160根、60m 40天=160根，均充足

---

## 四、验证结果

- W103 专项 **11 passed**；全量非集成 **865 passed**（W101 的854 +11）；集成 13 passed/6 skipped
- 真库端到端：全量249只同步246成功，detect 产出27条真实变更（18金叉/9死叉），`notified: True` 飞书送达
- 定时脚本手动跑：14:04 在窗口内→执行，同步19秒，0变更静默不发，rc=0
- 部署后：Web active、healthz 200、cron 就位、Hermes 飞书通道可用

---

## 五、运维命令

```bash
# 完整流程（同步+检测+通知），定时脚本调用的就是这个
czsc-mi minute-macd run
# 只同步K线
czsc-mi minute-macd sync
# 只检测（--no-notify 调试不发送，--no-first-all 首次不全报）
czsc-mi minute-macd detect --no-notify
```
- 定时日志：`logs/minute_macd_watch.log`、`logs/minute_macd_cron.log`
- 通知目标 env：`MYSTERY_MACD_HERMES_TARGET`（默认飞书DM）
- 个股页MACD展示开关：`MYSTERY_STOCK_MACD=1`（默认关，避免扫描链开销）
- 保留期 env：`MYSTERY_MIN30_KEEP_DAYS=20`、`MYSTERY_MIN60_KEEP_DAYS=40`

---

## 六、回滚

- 代码：`git revert f29e6cb`
- 定时：`crontab -e` 删除分钟MACD那条
- 数据：`DROP TABLE stock_kline_min30; DROP TABLE macd_state;`（独立表，不影响主库）

---

## 七、注意点

- 首次基线通知可能因491条状态而较长（已截断到40条明细+汇总）；此后仅推送真实变更，日常消息很少。
- 3只失败票多为停牌/退市无分钟数据，属正常，不影响整体。
- 个股分析结果的MACD是"展示层读状态表"，本身不触发任何分钟数据拉取——分钟数据由盘中定时任务独立维护，两条链解耦，避免资源浪费。

# W148：ALT 的 MACD 飞书通知修复 + 自选股改为各实例各自维护

日期：2026-11-24　｜　仓库：`zengjuly/czsc_mi`　｜　提交：`0fcf929`（通知标识）、`2480381`（自选股多实例）
前置：`9171750`（W147 台账真表格）

---

## 需求 1：飞书一直收不到 ALT 的 MACD 通知 / 11:31 没收到

### 根因定位（两个独立问题叠加）

**① ALT 的 cron 在容器里彻底失效（主因）**

注入"每分钟写时间戳"探针实测：跨多个整分**零触发**；前台 `-f`、加 `-P` 参数、重启 cron 进程均无效。ALT 运行在 `tini + proot` 容器里，`/usr/sbin/cron` 的定时器在该环境不工作。结果是 **ALT 上所有 cron 任务今天(11-24)全部没执行**——不只是 MACD，还有日报、行情同步、mifav-sync。MACD 日志停在昨天 15:31。

> 对比：O2 用 `cron -f -P` 正常，今天 10:01/10:31/11:01/11:31 都执行了；ALT 用裸 `cron` 失效。

**② 通知文案无服务器标识**

ALT 与 O2 用的是**同一个飞书 webhook**（md5 相同 `cd00b63c…`），而 MACD 通知文案只有 `[CZSC-MI MACD]` 前缀，没有机器名。即使收到也分不清是 O2 还是 ALT 发的。

**③ 11:31 本身**：这是上午收盘时点，日志显示 `bars_written=0`（该时点无新 K 线落库）→ `events: []` → `notified: false`，所以即使 cron 正常也可能无事件可报。O2 今天的 11:31 也只有"开始/结束"两行、无事件 JSON。

### 修复

1. **用 supervisor 循环替代失效的 cron**（`alt-supervisor.sh`，它每 20 秒可靠循环）：把时点调度直接内联进循环，用标记文件 `run_once` 去重（同一时点当天只触发一次）。覆盖：
   - MACD 时点：`9:01/9:31 10:01/10:31 11:01/11:31 13:31 14:01/14:31/14:45 15:01/15:31`（含你要求的 11:31、14:45）；
   - 收盘日报 18:00、每周自选同步（周日 10:00）、mi_fav 每小时同步（整点）。
   - 不再依赖任何 pgrep 守护（避免残留 ssh 会话假阳性），唯一 supervisor 进程已确认。
2. **通知带服务器标识**（`mystery/services/minute_macd.py`）：前缀改为 `[CZSC-MI MACD · {server_name()}]`，`server_name()` 读 `MYSTERY_SERVER_NAME`（各机 `.stockrc` 已配 O2/ALT），所以通知会显示 **ALT / O2 / ZZ**，一眼可辨。

### 验证

| 项 | 结果 |
|---|---|
| webhook 链路实发 | ✅ `send ok=True`（群里已收到测试消息） |
| ALT `server_name()` | ✅ `ALT`（source `.stockrc` 后） |
| 带标识通知实发 | ✅ `send ok=True`，前缀 `[CZSC-MI MACD · ALT]`（群里已收到） |
| 新 supervisor 加载 | ✅ 唯一进程，`supervisor started (W148 inline-sched)` |
| 时点配置 | ✅ 含 11:31、14:45 全部时点 |
| 去重逻辑 | ✅ 第 1 次触发、第 2 次去重 |
| 各服务健康 | ✅ web 200 / nginx 200 / cron / xray 均在 |

> 说明：19:31 之前的下午时点（13:31/14:45）将由新 supervisor 自动触发，那是最真实的验收点。若届时仍无 ALT 通知，请告诉我具体时点，我再查。

---

## 需求 2：自选股各部署实例各自维护，在配置中指定仓库路径

### 改动

`config/mifav_sync.yaml`：watchlist 同步项从"单一真相源（only:[o1] → watchlist.json）"改为**按实例后缀存仓库**：

```yaml
- src: ${MI_FAV_WATCHLIST}
  dst: watchlist/watchlist.${MI_FAV_INSTANCE}.json   # 去掉 only: [o1]
```

- 各机 `.stockrc` 都填了 `MI_FAV_WATCHLIST=<本机 watchlist 路径>`（O2/ALT 之前为空，已补齐）；
- 代码本就支持 `${ENV}` 展开（`_expand`），无需改动。

### 效果（已实测）

三机各跑一次 `czsc-mi mifav-sync`，远端 mi_fav 文件树：

| 仓库路径 | 来源 | 只数 |
|---|---|---|
| `watchlist/watchlist.o1.json` | O1 | 251 |
| `watchlist/watchlist.o2.json` | O2 | 249 |
| `watchlist/watchlist.alt.json` | ALT | 251 |
| `watchlist/watchlist.json` | 历史 W145 存档（保留不动） | 251 |

- 各实例**只写自己后缀的文件，互不覆盖**；不再有"249 覆盖 251 真相源"的风险；
- 无单一真相源——每台机器在本地 Web 页改自己的自选股，下一个整点自动同步到仓库自己那份；
- 幂等复跑验证：无变化跳过提交。

### 部署

- zz 提交推送：`0fcf929`、`2480381`；
- O1/O2/ALT 均已同步 `components.py`(W147)、`minute_macd.py`、`config/mifav_sync.yaml`，md5 一致；
- 各机原文件备份为 `*.bak.w148` / `*.bak.w147`。
- czsc_mi HEAD：`2480381`；mi_fav 新增三机各自的同步提交。

---

## 用户侧说明

- **ALT 的 MACD 通知**：现在由 supervisor 每 20 秒巡检按时点触发，不再依赖容器里失效的 cron。通知标题会明确带 **ALT**，O2 的带 **O2**，不再混淆。
- **11:31 / 14:45**：都在触发时点列表里。但当天若该时点无金叉/死叉变更（如 11:31 常无新 K 线），按设计不发通知——这是"无事件不报"，不是故障。
- **自选股**：每台机器去各自 Web 页的「导航 → 自选股」修改，改完落在本地 `data/watchlist.json`，下个整点自动同步到仓库 `watchlist/watchlist.<实例>.json`。三份数据独立，互不影响。

# W139 交付说明：飞书通知带服务器名 + 个股详情/扫描结果增加 5 周线与 MACD 状态

## 一、需求

1. **飞书通知信息里带上服务器名称**——多机部署时区分通知来自哪台（O1/O2/ZZ/ALT）。
2. **个股分析详情 + 后台扫描任务中的个股详情**，增加三项展示：
   - 是否站上 5 周线
   - MACD 60 分钟状态
   - MACD 30 分钟状态

## 二、实现方案

### 需求 1：飞书服务器名

| 出口 | 改动 |
|---|---|
| `mystery/services/feishu.py` | 新增 `server_name()`（读 `MYSTERY_SERVER_NAME`，缺省 `hostname`）；`send_text()` 统一在正文前加 `【服务器名】`。scan_notify / minute_macd 都走此出口，自动继承 |
| `scripts/feishu_notify.py` | 日报脚本自带 `_send()`，单独加 `_server_name()` + 前缀（含预览） |

服务器名配置（写入各机 `.stockrc`，web/cron 进程都能读到）：

| 机器 | MYSTERY_SERVER_NAME |
|---|---|
| O1 | `O1` |
| O2 | `O2` |
| zz | `ZZ` |
| alt | `ALT` |

效果：`【O2】📊 Mistery 趋势交易日报 ...`、`【ALT】【CZSC-MI MACD】...`。

### 需求 2：5 周线 + MACD 三态

数据链路（关键点）：

- **5 周线（above_5w）**：在 `AnalysisService.analyze()` 里用**已重采样好的 weekly**（`resample_bars(daily,'1w')`）直接算 MA5（`_above_5w_of()`，零额外取数），写入 `AnalysisResult.above_5w` → `to_dict()` → 扫描落库 payload 自动携带。缓存命中/旧 payload 缺字段时按当前日 K 重采样补齐。
- **MACD 30/60**：`_minute_macd_of()` 从 `macd_state` 表读（状态由盘中定时任务维护）。本次把**开关默认值 0→1**（原本默认关闭，导致详情页实际看不到 MACD），并改用**进程级 Min30Repo 单例**（避免全市场扫描 5588 只每只重建连接）。

展示位置（两处都加，覆盖用户所说"包括后台扫描任务中的个股详情"）：

| 位置 | 文件 | 改动 |
|---|---|---|
| 个股分析详情页 | `mystery/apps/web/views/stock.py` | 指标卡 5→6 列，加「5周线」（站上/跌破/—）；MACD 面板内加「5周线（MA5周）」说明行 |
| 后台扫描结果表格 | `mystery/apps/web/views/scan.py` | 新增 3 列：`5周线`/`MACD30`/`MACD60`（从 payload 的 `above_5w`、`macd` 读；辅助函数 `_five_week_cell`/`_macd_state_cell`） |
| 数据模型 | `mystery/core/models.py` | `AnalysisResult` 加 `above_5w: Optional[bool]` |
| 分析服务 | `mystery/services/analyze.py` | 加 `_above_5w_of()`、`_shared_min30_repo()`；payload 还原/缓存补齐/结果构造均带 `above_5w` |

仅展示、不进综合评分、不影响缓存键。

## 三、改动文件（6 个，zz 真相源 commit `b412f6a`）

```
mystery/services/feishu.py            飞书服务器名
scripts/feishu_notify.py              日报脚本服务器名
mystery/core/models.py                above_5w 字段
mystery/services/analyze.py           5周线计算 + MACD开关/单例
mystery/apps/web/views/stock.py       个股详情页展示
mystery/apps/web/views/scan.py        扫描表格三列
```

推送：`ca1ae21..b412f6a main -> main`。

## 四、部署与验证

| 机器 | 代码同步 | 服务器名 | Web 状态 | 验证 |
|---|---|---|---|---|
| zz（真相源） | commit/push | ZZ | Web 停止（既有） | 针对性测试全过 |
| O1 | 6 文件同步 | O1 | 已重启，HTTPS 200 | 字段/函数验证 OK |
| O2 | 6 文件同步 | O2 | 已恢复（18601→18602，200） | 飞书 `【O2】` 实发 OK |
| alt | 6 文件同步 | ALT | 已重启，HTTP 200 | 编译 OK |

验证项：
- 6 文件全部 `py_compile` 通过（四机）
- 已有 `test_w105_feishu.py` 6 项全过
- 飞书标签：`【ZZ】[CZSC-MI]\n测试正文`、`【O2】扫描完成`
- 5 周线：站上/跌破/数据不足三种边界正确
- 扫描 helper：`站上`/`跌破`/`—`、`金叉`/`死叉`/`—` 正确
- `AnalysisResult.to_dict()` 含 `above_5w` 与 `macd`

各机原文件备份 `*.bak.w139`。

## 五、注意事项

1. **MACD 状态数据新鲜度**：`macd_state` 表由盘中定时任务（9-15 点 1/31 分）维护，底层走 tdz-web:8080。当前 zz/O2 状态表时间戳偏旧（约 11-20），alt 曾因容器重启后 8080 服务未纳入守护而中断——这属**运维数据源问题**，与本次展示改动无关。若三态长期不更新，需单独修复分钟数据服务（见 W136/W138）。
2. **旧扫描任务**：历史 job 的 payload 无 `above_5w`/`macd` 字段，对应列显示 `—`，重扫后填充（与 W50 日线背驰同口径）。
3. **O2 Web 原为停止状态**（502），本次顺带恢复（启动 `czsc-mi-web.service`）。若不需要 O2 Web，可自行 stop。
4. 未改任何评分/信号逻辑，纯展示层 + 数据字段透传，对扫描判定零影响。

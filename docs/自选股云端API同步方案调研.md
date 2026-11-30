# 自选股云端 API 同步方案调研

> 调研时间：2026-11-19　目标：找到「自选列表存云端、有 HTTP API 读取、不依赖本地 zxg.blk 文件更新」的方案，替换/补充 czsc_mi 当前的 `tdx_local` 自选来源。

---

## 一、结论速览

按你的两个硬标准筛选：**① 自选数据在账号云端（App/网页改动即同步）；② 有 HTTP API 读取，无需读本地文件**。

| 平台 | 读自选 API | 鉴权 | 是否依赖本地 | 官方性/稳定性 | 与你项目契合度 |
|---|---|---|---|---|---|
| **同花顺** | `ugc.10jqka.com.cn` 自选分组接口 | 账号密码 / Cookie | ❌ 纯云端 | 非官方协议，有风控风险 | ⭐⭐⭐⭐⭐ 项目已依赖 THS 生态 |
| **东方财富** | 妙想 `self-select/get`（`mkapi2.dfcfs.com`） | 官方 **apikey** | ❌ 纯云端 | ✅ 官方接口，最稳 | ⭐⭐⭐⭐ 需申请 apikey |
| **雪球** | `watch_stock()` / `watch_list()` | Cookie（`xq_a_token`） | ❌ 纯云端 | 读可用、写被风控封禁 | ⭐⭐⭐ token 会过期 |
| **富途 / moomoo** | `get_user_security`（官方 OpenAPI） | OAuth/签名 + **本地 OpenD 网关** | ⚠️ 数据云端，但需本地跑守护进程 | ✅ 官方最规范 | ⭐⭐ 引入本地进程 |
| **老虎证券** | Open API（主打交易/行情） | 开户+签名/OAuth | ⚠️ 需开户入金 | ✅ 官方 | ⭐ 自选非主打 |
| 腾讯自选股 | 仅 WorkBuddy 连接器内可用 | 账户授权 | — | 生态内，非通用 API | ⭐ 不适用 |
| 新浪财经 | 只有行情 API，无自选云同步 | — | — | — | ❌ 不满足 |

**推荐顺序：同花顺云端自选（首选，账号现成）→ 东方财富妙想 apikey（最稳，要申请）→ 雪球（兜底，读可用）。**

---

## 二、各平台详解

### 1. 同花顺（最契合）✅

- 云端自选分组存在账号下，走 `ugc.10jqka.com.cn` 的 HTTPS 接口（cookie 鉴权），与行情 TCP 协议独立。
- 开源实现可直接参考：
  - `sunnysab/ths-favorite`：`PortfolioManager(username, password)` 或注入 cookie，`get_all_groups()` / `get_self_stocks()` / 批量增删，纯 Python。
  - `volvoai/thspypc`：板块功能 `list_groups()` / `get_self_stocks()` / `add_stock()`，账号密码登录。
- 注意：`eq.10jqka.com.cn` 的 `getSelfStockList()` 走 App 内 JS 协议（`fl.selfCodeAction`），**只能在同花顺 App WebView 里调，服务器用不了**——别选这个。
- 优点：项目已经在用 THS（fuyao + MarketDB + `ThsClient`），账号/环境现成，改造成本最低。
- 风险：非官方协议，接口变更/风控可能导致 cookie 失效，需定期重登。

### 2. 东方财富妙想（最稳）✅

- 官方 Skill 接口 `mx_selfselect`：
  - 查询：`POST https://mkapi2.dfcfs.com/finskillshub/api/claw/self-select/get`
  - 增减：`POST .../self-select/manage`，body 用自然语言 `{"query":"把贵州茅台加入自选"}`
  - 鉴权：header `apikey: {MX_APIKEY}`，需在东方财富妙想 Skills 页面申请。
- 优点：**官方接口、最稳定**，返回结构化 JSON（含 `SECURITY_CODE`、`SECURITY_SHORT_NAME`、`MARKET_SHORT_NAME` 等），无需模拟登录。
- 风险：apikey 需申请；接口返回里夹带行情指标，字段较多。

### 3. 雪球（读可用、写被封）⚠️

- `pysnowball` 提供 `watch_list()` / `watch_stock(-1)`，cookie 鉴权（`xq_a_token=...;u=...`），纯云端读。
- `dsh-xueqiu` 已实现「登录态自选云端同步」：拉取云端自选镜像到本地。
- **重要**：实测雪球**写接口已被风控封禁**（openresty 403），读接口正常。所以只读自选列表没问题，但不要指望自动增删。
- 风险：token 会过期需定期更新；有 WAF/风控，请求要控频。

### 4. 富途 / moomoo（官方规范但要本地网关）⚠️

- 官方 OpenAPI `get_user_security(group_name)`，REST 版 `GET https://webapi.moomoo.com/api/v1.0/quote/user-security?group_name=...`，返回 `code`（如 `SH.600519`）、中文名、证券类型等。
- Python SDK 走 `OpenQuoteContext(host='127.0.0.1', port=11111)` —— **需要本地跑 OpenD 网关进程**。
- 严格说它不满足「零本地依赖」：自选在云端（App 改了能同步），但要常驻一个本地网关。若你只是想摆脱 zxg.blk 文件，它算半达标；想要完全无本地进程，不选它。

### 5. 老虎证券 ⭐

- 有完整 Open API，但核心是交易/行情，自选列表并非主打接口；个人需开户入金才能开 API 权限。作为自选来源性价比低。

---

## 三、对 czsc_mi 的落地建议

### 现状
- `watchlist` 表 `source` 枚举固定 `tdx_local | manual | scan`（`services/watchlist.py`）。
- 自选同步只有 `import-tdx`（读本地 `zxg.blk` / `blocknew` 多 .blk），必须有本地通达信客户端先更新文件。

### 推荐路径（同花顺云端优先）
1. **扩展 source 枚举**：新增 `ths_cloud`（或 `em_cloud` / `xueqiu`），来源文案同步。
2. **新增 adapter**：`adapters/watchlist_cloud.py`，统一接口 `fetch_watchlist() -> [{symbol, name, group}]`，各家实现：
   - `ths_cloud`：账号密码/cookie 调 `ugc.10jqka.com.cn`（参考 ths-favorite）。
   - `em_cloud`：apikey 调妙想 `self-select/get`，解析 `dataList[*].SECURITY_CODE / MARKET_SHORT_NAME`。
3. **新增 CLI/Web 入口**：`czsc-mi watchlist sync-cloud --provider ths_cloud`，复用现有 `add_to_watchlist(code, name, source)` 增量合并（保留 manual/scan，不覆盖）。
4. **接入每日管线**：可选在 `daily_pipeline.sh` 同步步骤后拉一次云端自选，实现「App 改自选 → 次日自动进池」。
5. **映射代码格式**：统一到项目 `normalize_symbol()`（sh/sz/bj 前缀），各源代码格式不同（同花顺 `600519.SH`、富途 `SH.600519`、雪球 `SH600519`）。

### 兜底与风控
- 云端拉取失败时**保留现有 watchlist 不清空**（延续已有「增量合并、不整体覆盖」语义）。
- Cookie/apikey 走 env，唯一事实源 `~/.stockrc`，不硬编码。
- 设置拉取超时与失败静默（不阻塞日报扫描）。

---

## 四、风险提示

- **非官方接口**（同花顺 ugc、雪球 cookie）本质是模拟登录，平台风控/改版可能导致失效，需预留维护成本；**官方接口**（东方财富妙想 apikey、富途 OpenAPI）稳定但有申请/开户门槛。
- 任何自选同步方案都只解决「股票池从哪来」，**不改变** K 线取数仍依赖 `ths/tdx/DuckDB` 本地数据源这一事实——两者是不同的依赖链。

---

*数据来源：各平台官方文档与开源实现（2026-11 联网核实），结合 czsc_mi 现有 `watchlist.py` / `tdx_local.py` 源码结构。本文为选型调研，未改动代码。*

---

## 五、实测：当前生产环境能否读到同花顺自选？（2026-11-19）

### 5.1 环境探查结论

| 探查项 | 结果 |
|---|---|
| THS 账号密码 / Cookie | ❌ 无。`~/.stockrc` 仅有 `HITHINK_FINANCE_API_KEY`（iFinD 机构数据接口，与自选无关）、`THS_FUYAO_SCRIPT`、`THS_MARKETDB_DIR` |
| 本地同花顺 PC 客户端 | ❌ 未安装（无 hexin / 10jqka 客户端目录） |
| 浏览器登录 Cookie | ❌ 各 Chromium profile 的 Cookies 库中 `10jqka/hexin/同花顺` 命中数均为 0 |
| ths-favorite / thspypc 库 | ❌ 未安装（venv 中仅 akshare 1.18.87，且 akshare 无个人自选读取接口） |
| W67「记住 Cookie」功能 | ⚠️ 那是 czsc_mi 自身 Web 登录 Cookie，与 THS 无关 |

### 5.2 接口实测（取 ths-favorite 真实路径，手机端 UA）

| 接口 | URL | 无凭证返回 |
|---|---|---|
| 自选 v2（新） | `https://t.10jqka.com.cn/newcircle/group/getSelfStockWithMarket/` | HTTP 200，`{"errorCode":-1,"errorMsg":"当前用户未登录","result":[],"isT":true}` |
| 自选 v1（批量） | `https://ugc.10jqka.com.cn/optdata/selfstock/open/api/v1/query` | HTTP 200，`{"status_code":401,"status_msg":"auth failed"}` |
| 分组查询 | `https://ugc.10jqka.com.cn/optdata/selfgroup/open/api/group/v1/query` | HTTP 200，`{"status_code":401,"status_msg":"auth failed"}` |

### 5.3 结论

**接口网络可达、路径有效（能拿到结构化 JSON，不是 404/超时），但当前读不到任何自选股——缺的是「账号登录态」。**

同花顺云端自选的读取链路是硬闭环：
1. 必须有 THS 账号密码 → 走 `auth.10jqka.com.cn/verify2`（RSA 加密登录）→ `upass.10jqka.com.cn/docookie2.php` 换取 cookie；
2. 读自选接口必须带这个登录 cookie（关键是 `userid` / `sessionid` / `signvalid`）；
3. 无 cookie → 接口明确返回「当前用户未登录 / auth failed」，`result` 为空。

生产环境目前**没有任何 THS 账号凭证**，因此现状是：**读不到**。这不是技术障碍，是缺凭证。只要提供一组 THS 账号密码（走一次登录换 cookie，或直接从已登录浏览器导出 cookie），按 5.2 的接口即可读到云端自选。

### 5.4 下一步可选路径

1. **提供 THS 账号凭证**（账号密码或 cookie）→ 可立即接通云端自选，按第三节方案落地 `ths_cloud` adapter；注意非官方协议有风控/改版风险，cookie 会过期需定期重登。
2. **改用东方财富妙想 apikey**（官方接口最稳，需申请 apikey）→ 无需模拟登录，但要新增一个申请门槛。
3. **维持现状**（读本地 tdx `zxg.blk`）→ 零改造，但仍依赖本地客户端更新。

> 实测仅做只读探测，未改动生产代码/数据；未使用也未泄露任何账号凭证。

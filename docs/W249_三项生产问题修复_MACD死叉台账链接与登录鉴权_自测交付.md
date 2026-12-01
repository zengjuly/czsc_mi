# W249 三项生产问题修复 —— 自测交付

> 日期：2026-12-01
> 触发：用户报告三个生产问题（宝新能源 30m MACD 死叉显示金叉 / 台账无详情与 Excel 链接 / 网站无登录鉴权）
> 性质：MACD 为 Python 展示层 bug 修复；台账为 Leptos 前端补齐；鉴权为 Axum 后端新增 + Leptos 前端闸门

---

## 一、问题① MACD 30 分钟死叉误显示金叉（宝新能源 000690）

### 现象
宝新能源 000690 的 30 分钟 MACD 实际已死叉，扫描报告 MACD30 列仍显示金叉。

### 根因链（W184 粘合死区连锁 bug）
用生产 venv 按原版口径复现，证据链完整：

| 环节 | 证据 |
|---|---|
| 真实 K 线 | min30 表 000690 最后一根 dt=2026-12-01 15:00 close=5.82，共 528 根 |
| 权威 MACD | dif=0.0621 < dea=0.0657，hist=-0.0073 → **死叉**（cross=death） |
| 死区判定 | 差值 0.0036 < 死区阈值（abs 0.01 / rel 0.02）→ `state="粘合"` |
| 状态表残留 | `macd_state` 表 30m state=金叉，dif=0.074/dea=0.0622，**ts=11:31:35**（上午快照） |
| 跳写表 | `minute_macd.detect_crosses` 中 `if cur not in ("金叉","死叉"): continue`，粘合态跳过 `put_state` |
| 报告读表 | payload `macd.30m.state=金叉`（ts 11:31），扫描表格 `macd_state(row,"30m")` 直接显示 |

一句话：`15:00 真实死叉 → 落入粘合死区 → 跳过写表 → 残留上午金叉 → 报告误显示`。

### 修复（三层，保留 W184 通知抑制意图）
1. **`mystery/core/macd.py`**：`macd()` 新增 `raw_state`（真实 DIF/DEA 方向，不受死区影响）；`summarize()` 带出。`state` 保留原语义（死区内=粘合）仅供通知翻转门闩。
2. **`mystery/services/minute_macd.py`**：`detect_crosses` 每轮都写 `macd_state`（写 `raw_state` 作 state），粘合态只抑制通知、不再跳过写表，杜绝陈旧快照。
3. **`mystery/services/analyze.py`**：`_minute_macd_of` 加 `_refresh_macid_if_stale` ——缓存 state 的 ts 落后于该 freq 最新已收盘 K 线时，按当前 K 线重算真实方向（展示层自愈，正常情况零开销，仅落后时重算）。
4. **`mystery/services/scan.py`**：`_backfill_macd_from_state` 扩展为对老 job 中已有但陈旧的 macd 也按 K 线刷新（表回填仅补缺失 freq，不覆盖刷新值）——任何历史 job 报告读取时自动纠正，不依赖一次性数据修复。

### 验证（O3 生产 venv 实测）
```
修复后 _minute_macd_of("000690.SZ"):
  30m: state=死叉, dif=0.0621, dea=0.0657, hist=-0.0073, ts=2026-12-01 15:00
  60m: state=金叉, dif=0.0635, dea=0.0492, hist=0.0286, ts=15:31:36
状态表原值(仍上午): 金叉, ts=11:31:35  ← 展示层已自愈，不依赖状态表刷新
```
测试 `tests/test_w249_macd_stale_state.py` **8/8 全绿**（含宝新能源场景、raw_state 死区无关性、粘合仍写表、真实翻转仍通知），W184 原 8 项无回归。

---

## 二、问题② 扫描任务台账无详情/Excel 下载链接

### 现象
「扫描任务台账（后台编排 + 历史扫描，详情单独打开）」表中，后台编排任务行即使已完成且有 `job_id`，Excel 报告列与操作列都显示「—」，无详情跳转与下载链接。

### 根因
`mystery-web/src/main.rs::TaskPanel` 的「① 后台编排行」渲染未使用 `job_id`：
- Excel 列固定 `<span>—</span>`；
- 操作列仅运行态显示「终止」，完成态显示「—」，不生成详情按钮。
「② 历史扫描 job」行本就有详情按钮 + Excel（按 `job_id` 匹配 `/api/scan/reports`），故只有历史行有链接。

### 修复
后台编排行改为：
- 按 `job_id` 匹配 `/api/scan/reports` 报告文件，有则生成 Excel 下载链接（`job_id>0` 才匹配）；
- 完成态（非 running）且 `job_id>0` 时，操作列生成「详情↗」按钮（新标签打开 `/?scan_job={job_id}`）；
- 运行中/无 job_id 行保持原「—」与「终止」按钮。

### 验证
无头浏览器（playwright）实测 O3 页面：台账 28 行、详情按钮 7 个、Excel 链接 3 个（与 `/api/scan/reports` 返回 job6 的 3 份报告一致）；JS 错误 0。

---

## 三、问题③ 网站登录无鉴权

### 现象
Rust Web 无任何鉴权，所有页面与 API 可直接访问（原版 Python Streamlit 有 PBKDF2 密码 + token + cookie 鉴权）。

### 方案（复用原版凭据，与 Python 互通）
新增 `mystery-server/src/auth.rs`：

| 能力 | 实现 |
|---|---|
| 凭据 | 读 `~/.config/czsc_mi/web_auth.json`（PBKDF2-HMAC-SHA256，200000 次迭代，user/salt/hash），与原版完全共用；文件不存在时鉴权自动关闭（向后兼容无凭据部署，不锁死访问） |
| 登录 | `POST /api/auth/login` 校验用户名+密码，成功签发 token 并写 HttpOnly cookie（48h） |
| token | `<exp>.<nonce>.<hmac32>`，密钥=SHA256("czsc_mi_auth_token:"+hash)，msg="<payload>\|<user>"——与 Python `make_auth_token`/`verify_auth_token` **互通** |
| 状态 | `GET /api/auth/status` 返回 `{required, authenticated}`；`?at=token` 验过转写 cookie（跨标签免登录） |
| 保护 | middleware 保护所有 `/api/*`，白名单 `/api/health` `/api/auth/*` `/api/plotly.js`；静态文件不拦 |
| 限速 | 文件级 `web_auth_fails.json`，8 次失败锁 60s（对齐原版） |
| token 来源 | `Authorization: Bearer` / `?at=` / cookie `mystery_auth` 三处 |

前端 `mystery-web`：
- `AuthGate` 组件包裹 App：启动查 `/api/auth/status`（带上 URL 的 `?at=`），`required=false`（无凭据部署）或已认证直接进主界面，否则显示登录页；
- 登录表单提交 `/api/auth/login`，成功后写 cookie 并进入；`style.css` 加登录页样式（深浅色变量适配）。

### 依赖与验证
- `Cargo.toml` 新增 `sha2`/`hmac`/`pbkdf2`/`hex`；
- Rust token 签名词对拍 Python：`auth.rs` 单测用生产凭据 fixture，`sign("1764600000.abc123def456")` = `faeea6769e2a224c3761e6df70367d6f`（Python HMAC 基准一致），**4/4 全绿**；
- `cargo check -p mystery-server` 0 错误，`cargo check -p mystery-web --target wasm32-unknown-unknown` 0 错误。

---

## 四、回归与自测汇总

| 项 | 结果 |
|---|---|
| Rust 全套 `cargo test --workspace` | **79 项全绿**（W248 的 77 + auth 4 单测等，0 失败） |
| W249 MACD 测试 `test_w249_macd_stale_state.py` | **8/8 全绿** |
| W184 MACD 死区测试 | 8/8 无回归 |
| O3 生产 venv 000690 自愈 | 30m 金叉→**死叉**（dif 0.0621/dea 0.0657/ts 15:00） |
| 无头浏览器台账 | 28 行 / 详情按钮 7 / Excel 链接 3 / JS 错误 0 |
| 编译检查 | server 0 错误、web wasm 0 错误 |
| CI run `46631810203`（commit 2467088） | **completed successfully**（6m42s，Rust Build #40） |
| O3 aarch64 release 编译 | server + web wasm 均成功（19:12 部署） |
| O3 生产鉴权实测 | status `required=true`；未登录 `/api/indices`=401；health=200（白名单）；错误密码=401；登录页无头浏览器渲染正常、JS 错误 0 |
| O3 生产 MACD | job13 一次性刷新 97/251 票，`scan_results_of(13)` 000690=死叉（0.0621/0.0657/ts 15:00） |

> 说明：O3 生产 venv 跑 `pytest tests/` 有 6 项失败（`test_no_hardcoded_paths` 命中历史 `scripts/sql_server.py`、`test_w158`/`w161`/`w90`/`watchlist_isolation`/`excel_summary`），均为**基线既有失败**，落在与 W249 改动完全无关的文件，非本次引入。

---

## 五、部署注意

- 鉴权启用以凭据文件存在为准：O3 已有 `~/.config/czsc_mi/web_auth.json`（user=zeng），部署新 server binary 后自动生效；
- 登录后 cookie `mystery_auth`（HttpOnly/48h），同源请求自动携带；
- 已签发的 Python 旧 token（`?at=`）在 24h 内仍被 Rust 端认可（算法互通）。

## 六、常用命令

```bash
# 本地测试
cd /tmp/czsc_rust
python3 -m pytest tests/test_w249_macd_stale_state.py tests/test_w184_macd_deadzone_unclosed.py -q
cd rust && cargo test --workspace

# O3 生产验证 000690
echo '<base64脚本>' | base64 -d | /home/ubuntu/stock/venv/bin/python

# O3 鉴权接口
curl -s https://o3.zzhappyxiaowu.dpdns.org/api/auth/status
curl -s -X POST https://o3.zzhappyxiaowu.dpdns.org/api/auth/login \
  -H 'Content-Type: application/json' -d '{"user":"zeng","password":"..."}'
```

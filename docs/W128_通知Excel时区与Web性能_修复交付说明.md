# W128 飞书通知/Excel 下载、时区、Web 性能 三项修复

> 承接 W125/W126/W127。分离部署（O1 展示 / O2 数据）后又暴露三个问题，本次一并修复。

## 问题一：晚上的自选后台扫描没有飞书通知，也没有 Excel 下载

### 根因（分离部署引入，三重叠加）
1. **O1 没有飞书 webhook**：后台扫描从 O1 Web 拉起（W125），CLI 跑在 O1，但 `~/.config/czsc_mi/feishu_webhook` 只在 O2。通知发送读不到 webhook。
2. **自选扫描无 job_id 被跳过**：通知钩子条件是 `if rc==0 and job_id`，而 `--watchlist` 自选扫描不写 `scan_jobs` 表，`job_id=None` → 通知根本没触发。
3. **Excel 落错位置**：CLI 在 O1 生成 Excel 到 O1 的 output，但下载直链 `/reports/` 的真相源在 O2，O1 生成的报告同步不过去 → 链接 404。

### 修复
| 项 | 内容 |
|---|---|
| webhook | 从 O2 复制 `feishu_webhook` 到 O1（600 权限） |
| SSH 密钥 | 配置 O1→O2 免密（私钥 O1 `~/.ssh/id_ed25519_o2sync`），用于同步 Excel |
| scan_notify.py | `notify_scan_result` 支持 `job_id=0`：无 job_id 时用 `find_latest_daily_excel()`、详情链接改指扫描记录页 |
| cli.py | 钩子改为 `if rc==0`；扫描完成后先 `scp` Excel 到 O2 output，再发通知（无 job_id 也发）；同步失败仅告警不影响通知 |

### 验证
- 无 job_id 通知实测：`text_ok=True`，返回正确 O2 直链（飞书群已收到验证消息）。
- Excel 同步 O2：scp 成功，O2 output 文件到位；经 O1 `/reports/` 反代下载 `HTTP 200`，字节数与源文件一致。
- 备份：`scan_notify.py.bak.w128`、`cli.py.bak.w128`。

## 问题二：czsc_mi 显示时间不是东八区

### 根因
O1（Web 展示端）时区是 `Etc/UTC`，O2/zz 都是 `Asia/Shanghai`。页面和台账时间由 O1 生成，故显示 UTC。

### 修复
- `timedatectl set-timezone Asia/Shanghai`，并修正残留的 `/etc/timezone`（`Etc/UTC`→`Asia/Shanghai`）。
- 重启 `czsc-mi-web.service`。

### 验证
- `date` 显示 `20:58 CST`，Python `time.tzname=('CST','CST')`，Web 进程启动时间正确。
- 注意：**历史台账记录**仍是旧 UTC 字符串（如 `2026-11-22T12:11`），改时区只影响**新记录**。

## 问题三：Web 打开详情和页面还是慢

### 根因（量化）
- `scan_results_of(slim=True)` 读 5588 行：O2 端 SQLite 几十个 `json_extract` 计算 9~31s + 经 shim HTTP 传输 → O1 侧 **21~54s**。
- 无缓存：每次 rerun / 切信号标签 / 重新打开都重查。
- 前端 P2b 分页（200行/页）无效：数据是全量加载后才切片。
- `st.cache_data` 缓存命中仍要 10.5s——大 list 每次命中要 pickle 反序列化 5588 行 dict。

### 修复（分层）
| 措施 | 效果 |
|---|---|
| 详情页结果/元数据改 `@st.cache_resource` 缓存（按 job_id+signal，24 条） | **命中 0.0027s**（vs cache_data 10.5s，提升约 4000 倍）；job 完成后数据静态，进程内存共享无需序列化 |
| shim 客户端 + O2 sql_server 加 gzip 压缩（`Accept-Encoding` 协商，>2KB 压缩） | 降低大结果集传输开销；小查询链路正常 |
| 实测验证服务端 `LIMIT 200` 仅 0.094s（后台知识储备，若后续首屏仍需优化可做服务端分页） | — |

### 验证
| 项 | 首次 | 缓存命中 |
|---|---|---|
| 详情页结果行（5588 行） | 20.29s | **0.0027s** |
| 元数据 | 0.59s | 0.0002s |
| 小查询（gzip 链路） | — | 0.034s |

> 首次打开仍需 ~20s（O2 端 json_extract 计算固有开销）；但**重复打开、切信号标签、刷新页面均为毫秒级**。若要求首次也秒开，需进一步做服务端分页（只查当前页 200 行，实测 O2 端 0.094s），改动较大，本次未实施。

### 备份
- `mystery/apps/web/views/scan.py.bak.w128`
- O2 `scripts/sql_server.py.bak.w128`、O1 `sitecustomize.py.bak.w128`

## 最终服务状态
- O1 时区 Asia/Shanghai，Web active
- O1 飞书 webhook + O2 免密密钥就位
- O2 czsc-sql.service active（gzip 版）
- 详情页 cache_resource 生效

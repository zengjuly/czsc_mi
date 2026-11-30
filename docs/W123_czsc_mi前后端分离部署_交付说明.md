# W123 czsc_mi 前后端分离部署交付说明

> 目标：O2 只做数据分析+定时任务+持有数据库，停掉 O2 的 Streamlit；O1 作为瘦前端负责 Web 展示，对外 `https://o1.zzhappyxiaowu.dpdns.org:18601`。O1 不存、不读那 2.66GB 数据库文件，所有数据经加密 HTTP 从 O2 获取。

## 一、最终架构

```
用户浏览器
   │  https://o1.zzhappyxiaowu.dpdns.org:18601
   ▼
[O1 137.131.49.89]  nginx(18601 SSL) ──► Streamlit(18602)
   │                                        │
   │  view/service/core 全部原样运行（Python 3.14 + 全套依赖）
   │  sitecustomize 拦截 sqlite3.connect / pandas.read_sql_query
   │
   │  HTTPS + X-SQL-Token，SQL over HTTP
   ▼
[O2 129.146.81.231]  nginx /sql/ ──► sql_server(18610) ──► mystery_cache.db (2.66GB)
   │
   └─ 定时任务(18点日报 / 9-15点MACD) + 日报/飞书通知照常
```

**核心机制**：O1 上 Python 启动即加载 `sitecustomize.py`，把 `sqlite3.connect` 与 `pandas.read_sql_query` 透明替换为 HTTP 客户端。czsc_mi 的 **view/service/core 代码零改动**——它们以为自己在读本地 SQLite，实际全部经 HTTPS 打到 O2 的真实库。

## 二、改了什么

### O2（数据端）
| 项 | 内容 |
|---|---|
| 新增 `scripts/sql_server.py` | 纯标准库 SQL-over-HTTP 服务，支持 execute/executemany/executescript，监听 127.0.0.1:18610 |
| 新增 systemd `czsc-sql.service` | 常驻、开机自启、MemoryMax=512M，token 从 EnvironmentFile 注入（不进 ps 命令行） |
| nginx 新增 `location /sql` | 反代 18610，对外 `https://o2...:18601/sql`，token 鉴权（48 位随机），nginx -t 通过 |
| **停止** `czsc-mi-web.service` | 已 stop + disable，不再自启 |
| 保留 | crontab 定时任务、/reports/ 直链、SQL 服务 |

### O1（展示端）
| 项 | 内容 |
|---|---|
| Python 3.14.10 | 用 uv 安装（7 秒），与 O2 的 3.14.4 同 ABI，全套依赖 wheel 可得 |
| venv `/home/ubuntu/stock/venv` | 装 93 个依赖（复用 O2 pip freeze）+ editable 装 mystery/marketdb |
| 代码 | rsync O2 的 czsc_mi(11M) + Financial-API/python(2.1M)，**不含任何数据库/数据文件** |
| `sitecustomize.py` | 装进 venv site-packages，拦截 DB 访问转 HTTP（核心） |
| `sql_env` | MYSTERY_SQL_API + TOKEN，chmod 600 |
| nginx 18601 SSL | 复用已有 o1 域名证书；`/`反代 18602，`/reports/`反代到 O2 |
| systemd `czsc-mi-web.service` | 常驻、开机自启、关闭 czsc 预热省内存 |
| web_auth.json | 从 O2 同步，登录口令不变 |

## 三、验证结果（全部通过）

| 验证项 | 结果 |
|---|---|
| 本地 shim 全链路单测 | 7/7（execute/参数绑定/description/executemany/pandas read_sql/executescript/连接方法） |
| O2 SQL 端点鉴权 | 带 token 返回真实数据 200；无 token 返回 401 |
| O1 透明读 O2 主库 | watchlist、scan_results(43098 行)、sector_meta(708)、fetch_bars(1100 根) 全部正常 |
| service 层 | AnalysisService / watchlist / scan / sector 全部正常 |
| 重计算链路 | `analyze_one_stock` 0.19s，缠论结构（317 分型+笔列表）、评分建议正常 |
| 浏览器冒烟 | 7 个页面全渲染、零 JS 错误；登录门正常 |
| **端到端写** | O1 经 shim 写入 → O2 库确认落库（测试数据已清理） |
| 定时任务 | 18 点日报、9-15 点 MACD cron 均保留 |
| /reports/ 直链 | O1 反代 O2，3.8MB Excel 正确下载 |

## 四、资源效果（切流前 → 后）

| 指标 | O2 之前 | O2 现在 |
|---|---|---|
| load average | 7~9（全市场扫描时） | **0.20** |
| 可用内存 | 367MB | **622MB** |
| streamlit 进程 | 占用大量 CPU/swap | 已消除 |

O1 承载 Web 后 load 0.20、Streamlit 占 21% 内存、可用 227MB。

## 五、对外访问与回滚

- **新入口**：`https://o1.zzhappyxiaowu.dpdns.org:18601`（登录口令与原来完全相同）
- O2 的 `o2...:18601/sql` 和 `/reports/` 仍可用（飞书通知的依赖）

**回滚**（如需）：
```bash
# O2：恢复 Streamlit
ssh ubuntu@129.146.81.231 'systemctl --user start czsc-mi-web.service'
# O2：如需把 o2 的 18601 根路径切回 Web，nginx location / 已经是反代 18602，无需改
# O1：停前端
ssh -i ~/.ssh/id_ed25519 ubuntu@137.131.49.89 'systemctl --user stop czsc-mi-web.service'
# DNS：把用户引导回 o2 域名即可（o1/o2 解析互不干扰）
```

## 六、注意事项 / 遗留

1. **O1 无 swap**，可用内存约 227MB。当前稳定；若未来全市场扫描误在 O1 触发导致内存吃紧，可加 1G swap（已验证 /dev/fuse 等正常，磁盘 36G 空闲）。
2. **交易日历告警**（`tool_trade_date_hist_sina` 更名）是既有问题，与本次分离无关，已回退主库正常工作。
3. **SQL 网关是内网敏感端点**：token 已 48 位随机 + chmod 600；若后续要更严格，可在 nginx 叠加来源 IP 白名单（O1 固定 IP 137.131.49.89）。
4. sitecustomize 是全局 patch，**任何**在 O1 venv 里跑的 Python 进程都会走远端 SQL。若将来要在 O1 跑需要本地库的脚本，用 `MYSTERY_LOCAL_DB_PATTERNS` 指定走本地。
5. O2 上 W121 遗留的 `feishu_file.py` 与飞书 app 凭证模板仍在（W122 起不再使用，无害）。

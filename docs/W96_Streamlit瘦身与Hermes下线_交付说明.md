# W96 交付说明：Streamlit 瘦身 + 下线 Hermes

> 版本 `v0.10.53` · 提交 `e41ecdd` · 已推送 `origin/main`（ahead=0）
> 目标：解决「一跑全量扫描，服务器就远程连不上」的内存根因

---

## 一、问题定位（实测）

机器：**4 vCPU / 3.7 GiB 内存 / 3.9 GiB swap（swappiness=60）**，回放峰值时可用内存只剩 **122 MiB**、swap 用掉 **2.8/3.9 GiB**、load **4.99**。

常驻占用拆开看：

| 进程 | 峰值 RSS | 处置 |
|---|---|---|
| Streamlit Web | **1346 MB** | 本轮瘦身 |
| Hermes gateway × 2 | 397 + 216 = **613 MB** | 本轮下线 |
| mariadbd | 153 MB | 保留 |
| apache2 多 worker | ~400 MB | 保留 |

**失联机制**：内存打满 → 内核直接回收 + 高频 swap → CPU 又被扫描 worker 占满 → `sshd` 接受连接后 fork/密钥交换排队超时；已建会话因 `ClientAliveInterval=0` 不探活，空闲约 10 分钟被 NAT 清表。`dmesg`/`journal` **0 条 OOM-kill** —— 不是被杀，是「活着但慢到不服务」。

---

## 二、Hermes 下线

两个 user 级 systemd 服务：`hermes-gateway.service`、`hermes-gateway-hermes_mry.service`。

```bash
systemctl --user disable --now hermes-gateway.service hermes-gateway-hermes_mry.service
```

| 项 | 结果 |
|---|---|
| 状态 | 均 `inactive` + `disabled`，无残留进程 |
| 释放内存 | **约 613 MB**（swap 同步从 2010MB 降到 1113MB） |
| 备注 | `mask` 未成功（unit 文件已存在于 `~/.config/systemd/user/`），但 `disable` 后开机不会自启；如需彻底禁用可把两个 `.service` 改名加 `.disabled` 后缀 |

---

## 三、Streamlit 瘦身（四层）

### 1）页面数据：整条 payload → SQL 投影（最大头）

原因：`scan_results_of` 对每行 `json.loads` 整条 **22 KB** payload，5453 行解析成 Python 对象约 **1.2 GB**，全市场扫描页单页就占 1190 MB。

做法：`scan_results_of(..., slim=True)` 改用 **SQLite `json_extract` 只投影 38 个展示字段**（含 `mystery.signal/resonance/checklist8/stage/vap_atr/main_wave/platform/technical`、`candlestick` 的 5 个摘要键、`chan` 的日/周背驰方向），在 SQL 侧完成裁剪，不再把整条 JSON 读进 Python。

### 2）Excel 导出：按需回读完整 payload

列表页只持有瘦身行；点「下载 Excel」时用 `job_id` 回读完整明细再生成，**列一个不少**。代价是点击瞬间有一次内存峰值（等同改造前的常态）。

### 3）缓存上界：`st.cache_data` 全部加 `max_entries`

此前全部默认 `max_entries=None`，`ttl=3600` 到期才清 —— 浏览股票越多内存越涨，这是「越用越卡」的另一半原因。

| 缓存 | 对象 | 上限 |
|---|---|---|
| `_plot_cache` | plotly 缠论图 | 16 |
| `_lightweight_cache` | czsc HTML（单份可达数 MB） | 4 |
| `_market_context_cached` / `_sector_drilldown_cached` | 指数+板块 dict | 4 / 8 |
| `_stock_pick_options` / `_market_env_line_cached` / `_sector_strength_table` | 列表/字符串 | 1 / 2 / 1 |
| `SectorClient._sector_kline_cache` | 板块 K 线 DataFrame | FIFO 48 |

### 4）运行参数：新增 `.streamlit/config.toml`

```toml
[server]
fileWatcherType = "none"   # 生产不热更，关 watchdog（省句柄与监听线程）
maxMessageSize = 50        # 默认 200MB，大表序列化缓冲区
maxUploadSize = 5
headless = true

[browser]
gatherUsageStats = false
```

---

## 四、效果（同一进程实测，AppTest 无头渲染七页）

| 场景 | 改造前 | 改造后 | 变化 |
|---|---|---|---|
| 首屏/个股页 | 155 MB | 154 MB | — |
| **全市场扫描** | **1345 MB** | **559 MB** | **−786 MB（−58%）** |
| **系统状态** | **2022 MB** | **840 MB** | **−1182 MB（−58%）** |
| 连续画 24 张图（每次新键） | 无上限增长 | +55 MB 后收敛 | 有界 |
| 全量 5587 行 slim 载入 | 1345 MB | **493 MB** | −63% |
| 单行序列化体积 | 22.1 KB | ~5 KB（30%） | −70% |
| 系统整体 used | 2992 MB | **1602 MB** | −1390 MB |

---

## 五、验证

| 项目 | 结果 |
|---|---|
| 表格字段对拍（job 111 随机 200 行，完整 vs 瘦身） | **0 处差异** |
| 七页面无头渲染 | 全部 `exceptions=0` |
| 全量非集成回归 | **`PYTEST_EXIT=0`** |
| Web 重启 | `active`，`/healthz=200`（首次即通），`/`、`/system`、`/scan` 均 200 |
| journal | 无 error / traceback |

> 对拍过程中发现并修掉一个真问题：首版白名单漏了 `high_120` 与 `mystery.technical`，导致「主力吸筹」列从「疑似吸筹」退化为「非吸筹」；补齐后 200 行零差异。这也是为什么没有只靠肉眼验收。

---

## 六、边界与后续建议

1. **未改 `vm.swappiness`（仍 60）**：需 sudo。建议降到 10，减少把 Web 热页换出后反复换入。
2. **Excel 导出仍有一次性峰值**：回读完整 payload 与改造前常态相同，但只在点击时发生。若导出全市场仍吃紧，可改成分批写 xlsx（工作量较大）。
3. **老 job 兼容**：`json_extract` 对缺失键返回 NULL，`_compact_row` 直接跳过该键，展示层本就有「缺键显示 '-'/'—'」的兜底，与改造前一致。
4. **类型微差**：`json_extract` 把 JSON 布尔返回为 0/1，展示层全部按真值判断，对拍已验证无差异；若有下游用 `is True` 严格比较需注意（当前无）。
5. **根治仍是加内存**：4 核 3.7G 跑 5500 只全市场 + Web + MariaDB 偏紧，加到 8G 后本轮改动仍有效（更宽裕）。

---

## 七、提交

```
e41ecdd W96 · v0.10.53：Streamlit 瘦身 + 扫描结果 payload 按需投影
b6ecbf1 chore: sync __version__ to 0.10.52
```

改动文件：`.streamlit/config.toml`（新增）、`mystery/services/scan.py`、`mystery/adapters/sector.py`、`mystery/apps/web/views/{scan,system,stock,sector,components}.py`、`pyproject.toml`、`mystery/__init__.py`。

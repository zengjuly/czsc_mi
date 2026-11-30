# W154 Nodaroo 部署 czsc_mi 教程勘误与修正方案

> 时间：2026-11-24　｜　触发：用户提供了一份"四步部署 czsc_mi 到 Nodaroo"的教程，要求核实
> 核查方式：登录 zz 真相源读实际代码（`pyproject.toml`、`config/config.yaml`、`mystery/apps/cli.py`、`mystery/adapters/ths.py`、`.stockrc`、仓库文件清单）
> 结论：**教程方向对，但有 3 处致命错误 + 2 处关键遗漏，照抄会直接部署失败或网页空数据**。修正后 Web 看板可以跑，但"在线数据源"这条路在 Nodaroo 上仍然不成立——只有上传现成数据库这一条路可走。

---

## 一、逐条勘误（对照用户提供的教程）

### ❌ 致命错误 1：Streamlit 入口文件路径写错

教程写：
```bash
streamlit run mystery/web/app.py
```
实际（源码 docstring 明确写 `运行：streamlit run mystery/apps/web/app.py`）：
```bash
streamlit run mystery/apps/web/app.py
```
仓库里 `mystery/web/` 目录**不存在**，入口在 `mystery/apps/web/app.py`。照抄会在启动时直接报 `file not found`。

### ❌ 致命错误 2：安装依赖漏了 `runtime` extra

教程让装 `.[web,chan]` 或退而求其次 `.[web]`。但 `pyproject.toml` 里数据源相关包在**独立的 `runtime` extra**：

```toml
chan     = ["czsc>=1.0.2,<2.0"]
web      = ["streamlit", "plotly", "pypinyin"]
runtime  = ["mootdx", "baostock", "duckdb", "requests"]   # ← 教程漏了这个
```

`mootdx`（通达信）、`duckdb`（本地行情库）、`baostock`、`requests` 全在 `runtime` 里。不装它：
- `czsc-mi sync` 的行情拉取会因缺 `mootdx`/`baostock` 失败；
- 第 5 步"初始化数据库"根本跑不通；
- Web 里读本地 `market.duckdb` 也缺 `duckdb` 包。

**修正**：
```bash
pip install -e ".[web,runtime]"        # Web + 数据源必需
pip install -e ".[web,chan,runtime]"   # 若要缠论展示（czsc 是纯 Python 包，非教程说的 Rust/PyO3，通常能装上）
```
> 附：教程说"czsc（Rust/PyO3 编译包）"不准确——`czsc>=1.0.2` 是 Python 包，装不上多是 numpy/pandas 版本问题，不是缺 Rust 编译链。

### ❌ 致命错误 3：环境变量少注入了整个数据源组（最关键）

教程只注入了 `MYSTERY_DB_PATH`、`HITHINK_FINANCE_API_KEY`、`MYSTERY_CHAN_*`。但 `.stockrc` 和 `config.yaml` 显示，**在线数据源需要一整组变量**：

```bash
# 同花顺扶摇在线源（第一主源 primary: ths_official）
export HITHINK_FINANCE_API_KEY=...
export THS_FUYAO_SCRIPT=/.../fuyao.py          # ← 在线拉取脚本，教程完全没提
export THS_MARKETDB_DIR=/.../                   # ← 本地 DuckDB 行情库目录
export MARKETDB_DB_PATH=/.../market.duckdb      # ← 具体库文件
export MARKETDB_DATA_ROOT=/.../

# 通达信兜底源
export TDX_API_URL=http://...:8080/api          # ← 默认 http://localhost:8080/api
export TDX_VIPDOC_DIR=/.../vipdoc               # 本地通达信数据目录
export TDX_HOME=/.../

# 输出目录
export SOURCE_REPORT_DIR=...
export MYSTERY_REPORT_DIR=...
export MYSTERY_SERVER_NAME=...
```

`config.yaml` 的降级链是 `db → ths → tdx_api → tdx_local`。只给一个 API Key 而无 `THS_FUYAO_SCRIPT`/`market.duckdb`，扶摇源拿不到数据；`tdx_api` 默认指向 `localhost:8080`（容器里没有这个服务），`tdx_local` 需要通达信 vipdoc 目录（容器里也没有）。**结果就是三路数据源全断，`sync` 拉不到任何行情，网页打开是空的。**

### ⚠️ 关键遗漏 4：数据源脚本和本地行情库不是仓库内资产

我实际查了 zz 的文件系统：

| 资产 | 位置 | 是否在 czsc_mi 仓库内 |
|---|---|---|
| `fuyao.py`（扶摇在线脚本） | 外部 `stock_analyzer/` 等目录，**`git ls-files` 中无** | ❌ 否 |
| `marketdb` 模块 | 外部 `Financial-API/`，**仓库内无** | ❌ 否 |
| `market.duckdb`（本地行情库） | `/home/ai/ai_runner/stock/czsc_mi/data/market.duckdb`（另有 Financial-API 两份） | ❌ 未纳入 git |

教程假设"上传 czsc_mi.zip 即可在线拉取"——但**在线数据源的执行脚本和缓存库根本不在仓库里**，光传仓库代码无法获得在线数据能力。这是 W151 评估里"全栈复刻不可行"的核心原因，这份教程没有触及。

### ⚠️ 关键遗漏 5：数据库体积与"上传现成库"的可行性

教程方法 A 说"SFTP 上传已有的 mystery_cache.db"。实际生产库 **3.4 GB**（另有 3.1 GB 备份），Nodaroo 免费档 50GB 存储放得下，但：
- 3.4GB 文件通过面板 SFTP 上传，耗时和稳定性是问题；
- 该库是 SQLite，跨机器可用，上传后网页能读历史数据展示；
- 但**没有数据源就无法增量更新**，只能看旧数据。

---

## 二、修正后的可落地方案（目标：Web 看板能看历史数据）

按优先级推荐：

### 方案 A（推荐，唯一稳妥）：上传现成数据库 + 看板只读

1. 建容器：Python 3.10/3.11 generic，记录分配端口。
2. 上传代码：`czsc_mi.zip` 解压到 `/home/container`（**入口是 `mystery/apps/web/app.py`**）。
3. 上传数据：SFTP 上传 `mystery_cache.db`（3.4GB）到 `/home/container/data/`。
4. 安装依赖（vendored 方式，避免 pip 联网/编译问题）：本地打包 venv 或 `pip install -e ".[web,runtime]"`，若 czsc 装不上则 `.[web,runtime]` 即可（缠论开关设 0）。
5. `start.sh` 修正版：

```bash
#!/bin/bash
cd /home/container/czsc_mi || cd /home/container
export MYSTERY_DB_PATH="/home/container/data/mystery_cache.db"
export MYSTERY_CHAN_ENABLED=0          # 未装 czsc 时设 0；装了可设 1
export MYSTERY_CHAN_SCORE=0
export MYSTERY_SERVER_NAME=nodaroo
mkdir -p /home/container/data
exec streamlit run mystery/apps/web/app.py \
  --server.port ${SERVER_PORT} --server.address 0.0.0.0 --server.headless true
```
> 端口变量名 `${SERVER_PORT}` 是 Pterodactyl generic egg 的惯例，实际以面板 Environment 里显示的为准。

6. Startup command 填 `bash /home/container/start.sh`；Console 点 Start，看到 `You can now view your Streamlit app` 即成功。
7. **放弃第 5 步"在线 sync"**——数据源脚本/本地库都不在容器里，跑不通。

### 方案 B（不推荐，工作量大）：把数据源也搬进容器

需要额外上传 `fuyao.py`、`marketdb` 包、`market.duckdb`，并注入全部 9 个环境变量，还要解决 fuyao.py 的依赖和 API Key 代理问题。**等于把 W151 评估里判为不可行的"全栈复刻"再做一遍**，投入产出比极低。

---

## 三、对教程"两个待确认问题"的回答

| 教程提出的问题 | 我的回答（基于源码核实） |
|---|---|
| Nodaroo Startup 选项卡可填字段？ | 我无法登录你的面板确认。Pterodactyl generic egg 通常有 Startup Command（可编辑）和环境变量区；若只有 `App Py File`，把 `start.sh` 逻辑改成 `app.py` 顶层调用 `subprocess` 启 Streamlit 亦可。请截图 Startup 页我可精确适配。 |
| czsc_mi 中 Streamlit 入口文件名？ | **`mystery/apps/web/app.py`**（不是 `mystery/web/app.py`）。源码 docstring 明确：`运行：streamlit run mystery/apps/web/app.py`。 |

---

## 四、结论

- **Web 看板本身**：技术上是单个 Streamlit 进程 + 单端口 + pip 依赖，符合 Nodaroo 单进程模型，**能跑**。
- **教程的 3 处致命错误**（入口路径、漏 runtime extra、漏数据源环境变量）会让照抄者直接失败或网页空数据，必须按上文修正。
- **"在线数据源"在 Nodaroo 上不成立**：fuyao.py 与 market.duckdb 都不在仓库内，教程"注入 API Key 即可在线拉取"的假设错误。只有**上传现成 3.4GB 数据库做只读看板**这一条务实路径。
- 这与 W151 评估结论一致：Nodaroo 适合"轻量只读展示端"，不适合"全栈计算 + 数据同步"。

如需我进一步操作，请提供 Nodaroo 面板 Startup 页截图或你是否已有 3.4GB 数据库可上传。

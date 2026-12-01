# W255 自测交付：板块清单去除无 K 线板块 + scan_signals 原生化（阶段4第2批）

## 一、背景与问题定位

用户反馈：**「去除不能获取 k 线的板块」+「继续 rust 重构」**。

### 问题1：无 K 线板块混在清单里

排查生产库 `/home/ubuntu/stock/data/db/mystery_cache.db`：

| 项 | 数量 | 说明 |
|---|---|---|
| `sector_meta` 启用板块 | 709 | 行业/概念混合 |
| `sector_kline` 有 K 线的板块 | 688 | — |
| **有 meta 但无 K 线** | **20** | 养殖业 881102、化学制品 881109、特钢 884184、面板 884094、乘用车 884099… |

这 20 个板块在 `/api/sectors`、`/api/sector/search`（首字母联想）、`/api/search/all`（全局搜索）里都会返回，用户点击后 `/api/sector/analysis` 拿不到 K 线，**无法分析详情**。根因是 `sector_meta` 先于 K 线入库的数据缺口，非 Rust 重构引入。

### 问题2：scan_market 阶段4剩余纯计算未原生化

`mystery/core/scan_signals.py` 的 `classify()` 是扫描结果"信号/标签"分类核心纯函数（每个扫描结果都调用），Rust `scoring.rs` 无对应实现。该函数只吃 `to_dict()` 的 dict、输出稳定键，适合原生化 + 金标对拍。

## 二、改动

### 1. 板块清单过滤无 K 线板块（数据层统一标志）

- **`data.rs::sectors()`**：SQL 增加 `has_kline` 标志列：
  ```sql
  CASE WHEN EXISTS(SELECT 1 FROM sector_kline k WHERE k.sector_code = 'ths_' || m.base_code)
       THEN 1 ELSE 0 END AS has_kline
  ```
- **三个 handler 统一过滤 `has_kline=0`**：
  - `/api/sectors`（板块清单）
  - `/api/sector/search`（首字母联想）
  - `/api/search/all`（全局搜索的板块分支）
- `sector_has_kline()` 辅助函数：对无 `has_kline` 字段的旧数据保守放行（避免误删）。
- 前端无需改动（数据来自上述 API）。

### 2. scan_signals 原生化（阶段4第2批）

- 新增 **`mystery_core::scan_signals`**，移植 `mystery/core/scan_signals.py`：
  - `classify()`：vap_atr_break / chip_low（缩量 AND 低位双门闩）/ chip_low_unknown / chip_quiet / true_resonance / 形态信号（bull_engulf / gap 三类 / low_ground_volume）/ 阶段识别 / 突破质量 / yearline_candidate / labels 全字段。
  - `three_resonance_of()`：三级共振只读（顶层 + mystery.resonance 双路径）。
  - `filter_by_signal()`：11 种信号过滤，对齐 Python 映射表。
  - 关键口径：
    - `unknown` 禁止当 True（无换手 → chip_low=False + chip_low_unknown=True）。
    - 平台低位只认代码真实写入的状态句「买横机会」。
    - Python `round(x, 4)` 用自实现 half-even `py_round4` 对齐（Rust `f64::round` 是 half-away，与 Python 不同）。
- 金标生成脚本 `scripts/gen_scan_signals_gold.py`：15 个 classify 用例（全默认/VAP突破/平台低位/缩量高位/回撤门/换手多路径/形态/缺口三类/阶段突破质量/250战法/数据缺失）+ 9 信号过滤 + 三级共振。
- 对拍测试 `tests/scan_signals_gold.rs`：递归逐字段比对（浮点 1e-9 容差，键集合严格一致）。
- **当前定位为库能力就绪**：Rust server 扫描仍走 Python 桥接、信号字段从已落库 DB 读取；待扫描编排器原生化后接入 `classify()`。

## 三、自测结果

| 测试 | 结果 |
|---|---|
| `cargo test -p mystery-core --test scan_signals_gold` | 2/2 通过（classify + filter 对拍） |
| `cargo test -p mystery-server sector_kline_filter_tests` | 1/1 通过 |
| `cargo test --workspace` | 全绿（server 44 项） |
| `cargo check -p mystery-server` / `mystery-core` | 通过 |

## 四、使用入口与验证方法

O3 生产 `https://o3.zzhappyxiaowu.dpdns.org/`：

- 侧栏「🏷️ 板块分析」：板块清单不再含无 K 线的养殖业/化学制品/特钢等；搜索联想同步过滤。
- 全局搜索输入「养殖业」等无 K 线板块名：不再返回板块类结果（避免点进去无法分析）。

API 验证（需 Bearer token）：
```bash
curl -s -H "Authorization: Bearer $TOK" "http://127.0.0.1:18620/api/sectors?kind=industry" \
  | python3 -c "import sys,json; d=json.load(sys.stdin); print(d['n'])"
# 改前 321 → 改后应减少（20 个无 K 线中含约若干行业板块）
```

## 五、改动文件清单

- `rust/crates/mystery-server/src/data.rs`（sectors SQL 加 has_kline）
- `rust/crates/mystery-server/src/main.rs`（sector_has_kline + 三处过滤 + 单测）
- `rust/crates/mystery-core/src/lib.rs`（注册 scan_signals 模块）
- `rust/crates/mystery-core/src/scan_signals.rs`（新增，原生移植）
- `rust/scripts/gen_scan_signals_gold.py`（新增，金标生成）
- `rust/crates/mystery-core/tests/scan_signals_gold.rs`（新增，对拍测试）
- `rust/crates/mystery-core/tests/fixtures/scan_signals_gold.json`（新增，金标）
- `DESIGN_DOCUMENT.md`（三处，W255 登记）

## 六、CI / O3 部署

- **CI**：本地 commit `d0d0613` → format-patch 上传 O3 → O3 commit `10b11bb` push 远端 main（本地/O3 tree hash 均 `a98bd2f` 一致）；CI run `46768679123` **completed success**。
- **O3**：aarch64 `cargo build --release -p mystery-server` + `trunk build --release` 均 EXIT=0；服务重启 PID 410437，health 200。
- **生产实测**（Bearer token）：
  - `/api/sectors?kind=industry`：**321 → 301**，`has_kline` 字段就位，无一 `has_kline=0` 项；`881102`（养殖业）/`881109`（化学制品）已不在列表。
  - `/api/sector/search?q=养殖`：仅剩「生猪养殖/肉鸡养殖/其他养殖」（有 K 线），无 K 线的「养殖业」已滤除。
  - `/api/search/all?q=养殖业`：板块类结果同步过滤。
  - 无头浏览器：板块钻取页清单显示 **301** 个，JS 错误 0。

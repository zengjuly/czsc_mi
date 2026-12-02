# W261 · 从 zz 获取 tdx_local 板块信息（屏蔽同花顺板块/指数 · 第一步）

> 日期：2026-12-02
> 触发：用户「屏蔽同花顺指数和板块，通过 tdx local 获取，先从 zz 上获取 tdx local 板块信息」。
> 承接：W260 用户明令铁律（指数/板块代码不通用；信息走 tdx_local、行情走 tdx_api）。
> 本轮定位：**分步走第一步——从 zz 真相源把 tdx_local 板块信息取出并落档**。屏蔽同花顺、接入 Rust 是后续步骤，本轮未改业务代码。

---

## 一、结论速览

| 项 | 结果 |
|---|---|
| zz 连接方式 | 经 O1 跳板 `ssh -i /root/.ssh/id_ed25519 -p 10022 ai_runner@o1.zzhappyxiaowu.dpdns.org`（hostname=`zeng`，user=`ai_runner`）；zz 域名仅 IPv6 不可直连 |
| zz 上通达信数据目录 | 行情 `/mnt/new_tdx/vipdoc`、板块 `/mnt/new_tdx/T0002/blocknew`（231 个 .blk 文件 + `blocknew.cfg`） |
| 解析方式 | 用**原版** `mystery/adapters/tdx_local.py` 的 `list_blk_files` + `_board_name_of` + `parse_blk_file`（口径零偏差，不自己造轮子） |
| 导出结果 | **231 个 blk 文件 → 57 个非空板块、2303 条成分股**（SH 1097 / SZ 1192 / BJ 14） |
| 数据产物 | `/workspace/zz_tdx_local板块信息.json`（33778 字节，md5 `bba1c4d2…`） |
| 本轮改动 | 无业务代码改动，纯数据探查+导出，零回归风险 |

---

## 二、关键板块样本（验证口径正确）

| 板块名 | 文件 | 成分数 | 前 3 只 |
|---|---|---|---|
| SB1 | SB1.blk | 470 | — |
| 1023三振 | 1023SZ.blk | 299 | 002354.SZ / 603986.SH / 300308.SZ |
| 0412 | 0412.blk | 284 | ... |
| 龙头 | LT.blk | 198 | ... |
| 自选股 | zxg.blk | 112 | 002129.SZ / 600775.SH / 600109.SH |
| 0328 | 0328.blk | 105 | ... |
| 机器人 | JQR.blk | 63 | ... |
| 关注 | GZ.blk | 59 | ... |
| **电力-算** | DL-S.blk | 48 | 300442.SZ / 601179.SH / 600312.SZ |
| 持仓股 | CCG.blk | 7 | 600109.SH / 601888.SH / 002533.SZ |

> 注：`电力-算`(DL-S.blk) 与生产 watchlist 中 000690.SZ 记录 `board:["电力-算"]` 对得上，证明这套 tdx_local 板块正是生产在用的口径。

---

## 三、数据结构（JSON）

```json
{
  "source": "tdx_local",
  "host": "zz(zeng)",
  "blocknew_dir": "/mnt/new_tdx/T0002/blocknew",
  "vipdoc_dir": "/mnt/new_tdx/vipdoc",
  "exported_at": "2026-12-02T20:25:38",
  "total_blk_files": 231,
  "nonempty_boards": 57,
  "total_members": 2303,
  "boards": [
    {"name": "电力-算", "file": "DL-S.blk", "count": 48,
     "codes": ["300442.SZ", "601179.SH", "..."]},
    ...
  ]
}
```

- 成分股代码已是内部格式 `600519.SH` / `000001.SZ` / `xxxxxx.BJ`（原版 `parse_blk_file` 输出），Rust 侧可直接用。
- 板块名为原版 `_board_name_of` 推导（优先 `blocknew.cfg` 真实展示名，如 `DL-S`→`电力-算`），非文件名缩写。

---

## 四、后续切换方案（待用户确认分批实施）

用户目标「屏蔽同花顺指数和板块，通过 tdx_local 获取」，本轮仅完成取数。后续需改的面（按影响范围排序）：

| 环节 | 现状（同花顺） | 目标（tdx_local） | 改动点 |
|---|---|---|---|
| 板块清单 `/api/sectors` | `sector_meta` 表（709 项，ths_/.TI 混合） | tdx_local 57 板块 | `native_sector.rs`/`data.rs` 改读板块快照 |
| 板块成分 `/api/sector/stocks` | `stock_sector_rel`（同花顺成分） | .blk 成分（本轮导出） | 数据源切换 |
| 板块强度 `/api/sector/strength` | `sector_kline`（ths_881xxx 指数 K 线） | ⚠️ 需 tdx_api 取对应通达信指数行情（W260 铁律：信息 tdx_local / 行情 tdx_api） | 需先建「tdx_local 板块 ↔ 通达信指数代码」映射 |
| 指数页 | `fetch_index`（ths→tdx_local） | tdx_api `/api/index`（通达信口径） | 明确来源标记，代码体系隔离 |
| 扫描/日报板块口径 | 同花顺行业分类 | tdx_local 板块 | 桥接脚本 + 计算内核 |

**关键风险（W260 铁律）**：tdx_local 板块多为**自定义板块/策略组**（如"1023三振""SB1""电力-算"），**没有对应的同花顺/通达信板块指数 K 线**。板块强度若仍要算，必须先确认每个板块用哪条指数行情——不能按数字套 `sh881xxx`（会串味）。这一点需在屏蔽同花顺前先定口径。

---

## 五、自测与回归

- 本轮纯数据探查与导出，未改任何 Rust/Python 业务代码，零回归风险。
- 口径验证：用原版 `tdx_local.py` 解析（非自造逻辑），57 非空板块、2303 成分，代码格式 SH/SZ/BJ 分布合理；`电力-算` 与生产 watchlist 记录对得上。
- 数据完整性：JSON 33778 字节，md5 `bba1c4d277c84764b05a883b632bfc4c`，关键板块抽检通过。
- 生产服务未改动（O3 health 正常）。

## 六、状态

- 产物：`/workspace/zz_tdx_local板块信息.json` + 本文档。
- zz 数据目录只读访问，未写入/修改通达信文件。
- 设计文档第 13 章登记 W261（52 份）。
- 后续：待确认第四节的屏蔽范围与板块强度口径后，分批实施 Rust 侧切换。

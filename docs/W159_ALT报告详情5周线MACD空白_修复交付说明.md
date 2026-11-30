# W159 交付说明：ALT 后台扫描报告详情「5周线 / MACD30 / MACD60」全空修复

> 时间：2026-11-24 · 性质：数据展示链路 bug（三机共性，非 ALT 独有）· 提交：`f6bd428`

## 一、现象

用户反馈：ALT 后台扫描报告详情表格里，「5周线」「MACD30」「MACD60」三列全部为空（显示 `—`）。

## 二、定位结论（根因不在数据，也不在代码版本）

分三步排查：

1. **代码版本**：ALT 与 zz 的 `scan.py`/`analyze.py` md5 完全一致 → 排除版本不一致。
2. **数据层**：ALT 生产库 job 128 的 `payload_json` 中 `above_5w`、`macd`（30m/60m 金叉/死叉）**都有值** → 排除数据缺失。
3. **展示读取链路**（根因）：报告详情表格用 `scan_results_of(job_id, slim=True)` 走 **W96 payload 瘦身白名单**投影读取，而白名单 `_SLIM_SCALARS` / `_SLIM_OBJECTS` 是在 W139「增加 5周线/MACD30/60 展示列」**之前**定义的，漏了这两个字段。投影时 `json_extract` 取不到 → 表格行里根本没有这两个键 → 三列恒为 `—`。

补充一个隐藏坑：即便把字段加进白名单，SQLite `json_extract` 会把布尔 `above_5w` 还原成整数 `1/0`，而单元格函数 `_five_week_cell` 用 `is True` / `is False` 判断，`1 is True` 为假 → 仍显示 `—`。必须显式转回 bool。

## 三、修复内容（`mystery/services/scan.py`）

```python
_SLIM_SCALARS = (..., "high_120", "above_5w")          # 新增标量
_SLIM_OBJECTS = (..., "index_analysis", "macd")         # 新增对象

# _compact_row 中：
if k == "above_5w":
    d[k] = bool(v)      # json_extract 返回 int 1/0 → 转回 bool
```

- 投影列顺序保持「scalars → objects」各自末尾追加，与 `_compact_row` 消费顺序严格对齐。
- `macd` 对象由 `json.loads` 正常还原为 `{'30m': {...}, '60m': {...}}`。
- 旧 job / 数据不足的行（`above_5w`/`macd` 为 NULL）投影不写入，仍显示 `—`，符合既有口径。

新增单测：`tests/test_w159_slim_report_fields.py`
- `test_slim_keeps_above_5w_and_macd`：验证 slim 行中 `above_5w is True/False`、`macd` dict 可解析、NULL 不写入。
- `test_report_cells_render_from_slim_rows`：端到端验证三列单元格输出「站上/金叉/死叉」（有 streamlit 时执行，CI 无则跳过）。

## 四、验证结果

| 项 | 结果 |
|---|---|
| 提交推送（zz 真相源） | `dc4c584..f6bd428` 已 push |
| zz 单测（venv，含 streamlit 端到端） | 2/2 通过 |
| O2 单测 | 2/2 通过 |
| ALT 单测 | 2/2 通过 |
| 三机文件 md5 | `scan.py=ca383e7a…`、`test=4ab3e905…` 完全一致 |
| ALT 真实库 job 128 端到端 | 249 行，前 20 行三列全有值（5周站上3/跌破17，MACD30、MACD60 全部有值，空=0） |
| O2 真实库 job 129 端到端 | 247 行，抽样三列全有值 |

## 五、分发与重启

- 用 base64 + md5 严格校验分发 `scan.py` + 新测试到 **O2**（`/home/ubuntu/stock/czsc_mi`）、**ALT**（`/opt/stock/czsc_mi`），清 `__pycache__`。
- **ALT Web**：supervisor 保活进程，精确 kill 旧 PID 59220 → 自动拉起新 PID 60109（23:34:20），`18601=200`、`25825(nginx)=200`。
- **O2 Web**：systemd user 服务，`systemctl --user restart czsc-mi-web.service` → 新 PID 617856，`18602=200`。

## 六、用户侧确认

刷新 ALT 报告详情页面（`https://se-sto04.tryaltare.ai:25825/`，任务台账 → 报告详情↗），三列应显示「站上/跌破」「金叉/死叉」而非空白。若浏览器有缓存，强刷（Ctrl+F5）。

> 备注：本次修复对 zz/O2/ALT 三机同时生效（共性 bug 一并修掉），不只是 ALT。

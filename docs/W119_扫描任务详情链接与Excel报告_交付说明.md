# W119 交付说明：全市场扫描页「扫描任务详情链接 + Excel 报告」

## 一、需求

用户要求：czsc_mi 全市场扫描页的**扫描任务详情不在当前页加载**，改为提供**详情链接**（新标签页打开）和 **Excel 报告**（每行直接下载）。

用户确认的形态：
- 详情链接：**新标签页链接**（点开独立详情页）
- Excel 报告：**每行直接下载**（优先 W98 已落盘报告，零重算秒下）
- 任务列表：**精简表格**（任务/交易日/范围/股票池/成功/失败/耗时/三浪/启动时间）

## 二、方案

把原来「下拉选中 job → 在当前页内联渲染 130+ 列大表 + 大盘研判」改为：

1. **精简任务表格**：`view_scan()` 的「最近扫描任务」区块改为逐行表格，每行给「查看详情↗」（新标签页）和「⬇ Excel」下载按钮；当前页不再加载任务结果大表。
2. **独立详情页**：新增 `view_scan_job_detail()`，通过 `?scan_job=ID&sig=<信号key>&at=<token>` 直达，单独渲染该任务的大盘研判 + 结果表 + 信号过滤 + Excel 下载。
3. **鉴权免登录**：详情链接内嵌 `make_auth_token()` 生成的 HMAC token（复用 W42 跨标签机制），新标签页 `require_login()` 验签自动放行；进入后清掉 query，避免刷新重复派发。
4. **Excel 秒下**：每行下载优先读 W98 同步落盘的 `扫描报告_job{ID}_*.xlsx`；老任务无落盘时提示进详情页现场生成。

## 三、改动文件

| 文件 | 改动 |
|---|---|
| `mystery/apps/web/views/scan.py` | 新增常量 `SCAN_SIG_OPTIONS` 与纯函数 `_sig_key_to_service` / `job_detail_url` / `job_list_table_rows` / `_job_excel_bytes`；新增渲染函数 `_render_job_list_table` / `view_scan_job_detail`；`view_scan()` 的任务区块改为精简表格；更新 `__all__` |
| `mystery/apps/web/app.py` | `main()` 在鉴权后检测 `?scan_job=` 参数，派发到 `view_scan_job_detail()` 并 return |
| `tests/test_w119_job_detail_links.py` | 新增 12 项测试（10 纯函数 + 2 AppTest integration） |

设计要点：
- 纯函数与渲染分离，详情 URL / 信号映射 / 表格行数据均可离线单测。
- 复用现有 `_render_market_overview` / `_render_scan_table` / `_render_excel_download`，详情页与旧内联页展示口径完全一致（大盘研判、指数/板块、个股 130+ 列、Excel 工作表结构不变）。
- 信号过滤用稳定的 key（如 `true_resonance`、`__market_mismatch__`）放进 URL，`__market_mismatch__` 仍走纯展示层六门闩过滤（不改信号、不动库）。
- 兼容老库：`job_list_table_rows` 兼容 6 元组 / 10 元组，缺字段兜底 `—`。

## 四、访问方式

```
# 全市场扫描页（Web → 全市场扫描 → 最近扫描任务）
https://o2.zzhappyxiaowu.dpdns.org:18601/       # 或用户惯用的访问入口

# 详情页 URL 形态（由「查看详情」自动生成，勿手敲 token）
.../?scan_job=<任务ID>&sig=<信号key>&at=<跨标签鉴权token>
```

- 点「查看详情↗」→ 新标签页打开该任务详情页，信号过滤链接也保持新标签直达（保留 at token）。
- 点「⬇ Excel」→ 直接下载该任务的同步落盘报告（job{N} 命名）。

## 五、验证结果

| 项目 | 结果 |
|---|---|
| Python 语法检查（O2/zz） | ✅ 通过 |
| W119 纯函数测试（10 项） | ✅ 全通过 |
| W119 AppTest integration（2 项：扫描页表格 + 详情页 query 直达） | ✅ 2 passed |
| 相关回归（W90/W98/web import/dangling names/pages smoke，26 项） | ✅ 全通过 |
| 生产健康冒烟（O2） | ✅ 18602 health 200 / 18601 HTTPS 200 / `?scan_job=1` 200，无服务异常 |
| 服务重启 | ✅ `czsc-mi-web.service` active，新 PID 正常监听 18602 |

部署范围：O2（`/home/ubuntu/stock/czsc_mi`，主 Web）已部署并重启；zz（`/home/ai/ai_runner/stock/czsc_mi`，服务当前停止但代码对齐）已同步。O1 无 czsc_mi 部署（VMess 节点 + zz 跳板），无需改动。

## 六、遗留与说明

- **生产目录无 git**：O2/zz 的部署目录是纯文件（无 `.git`），本次直接覆盖部署，未做 git 提交；改动前文件已备份（O2：`/tmp/scan.py.w119bak_20261121_210811`、`/tmp/app.py.w119bak_20261121_210811`；zz：`/tmp/scan.py.w119bak`、`/tmp/app.py.w119bak`）。
- **Excel 落盘前提**：每行秒下依赖扫描完成时同步生成的 `扫描报告_job{ID}_*.xlsx`（W98 机制）；历史 job / 前台扫描 / 回放任务无落盘，需进详情页现场生成（首次会补齐个股详情，略慢）。
- **pyarrow 序列化警告**：st.dataframe 对「三浪买点」列混合类型（str/float）有 ArrowTypeError 警告，为既有行为（原内联页同样存在），Streamlit 内部降级处理，不影响展示。
- **鉴权 token**：详情链接的 `at` token 24h 有效，含在 URL 中会进浏览器历史（本机内网个人工具威胁模型下接受，与 W42 个股详情链接一致）。

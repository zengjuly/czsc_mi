# W502 下线 sector_scan_panel.py 桥接残留

> 交付时间：2026-12-04　依赖：W498（stocks/top10 原生化）、W499（bg 原生化）、W501（wave3 组合按池重算）
> 目标：板块扫描三子命令（stocks/top10/bg）已全部原生化，删除遗留的 Python 桥接脚本与
> Rust 侧死代码，完成板块扫描链路「全量去 Python 桥接」。

## 一、背景与侦察结论

`sector_scan_panel.py`（rust/scripts/，6627 字节，W223 引入）曾承载板块成分股 Top10 同步扫描
与后台全量扫描。W498/W499 已把 `stocks`/`top10`/`bg` 三子命令全部迁到
`mystery-server::native_scan` 原生实现，脚本与桥接函数成为死代码。

本批下线前做了全量引用侦察（O3 生产环境）：

| 侦察项 | 结论 |
|---|---|
| Rust 侧 `run_sector_scan_script` 调用点（排除定义） | **0 处**（函数已标 `#[allow(dead_code)]`） |
| Rust 侧 `sector_scan_script` 字段使用 | 仅被该死函数引用 |
| Python 仓对 `sector_scan_panel` 的引用 | **0 处** |
| 生产 crontab / cron.d / systemd timer / unit | **0 处** |
| 脚本文件位置 | 仅 `rust/scripts/sector_scan_panel.py` 一份（git tracked） |

结论：可安全下线，无功能影响。

## 二、实现

**删除 Python 脚本**：`scripts/sector_scan_panel.py`（`git rm`，备份于 artifact 目录）。

**删除 Rust 侧死代码**（`crates/mystery-server/src/main.rs`，4 处）：

1. `AppState.sector_scan_script: PathBuf` 字段及 W223 注释；
2. `main()` 中 `MYSTERY_SECTOR_SCAN_SCRIPT` 环境变量读取与默认值初始化；
3. `AppState { ... }` 构造中的 `sector_scan_script` 字段；
4. `run_sector_scan_script()` 函数（同步 Python 子进程 + stdout JSON 捕获，含 `#[allow(dead_code)]`）。

**保留**：`valid_sector_name()`（仍被 2 个 handler + 单测使用）；W498 原生路径注释中的
历史说明（文档性引用，非代码依赖）。

## 三、验证

| 项 | 结果 |
|---|---|
| `cargo check -p mystery-server --locked` | 通过（0 error，仅历史 warning，无新增） |
| `cargo test -p mystery-server --locked` | **54 passed / 0 failed** |
| O3 release 编译 | 通过（02m27s，`target/release/mystery-server` 新二进制 04:10:37） |
| O3 服务重启 + 健康 | 通过（health 200，新进程 522048） |
| bg 子进程实机（去脚本后核心路径） | **job29 / n=17 / ok=true / status=done** |
| W501 组合重算回归（新二进制） | pool_size=17 / scanned=17 / scale_down=1.0（未被破坏） |
| 脚本/桥接残留引用 | 0（grep 确认） |
| GitHub Actions CI run #66（74b7f45） | **Success**（build-and-test 全绿，约 12m09s）|

## 四、影响面

- 纯死代码清理，生产行为不变；板块扫描 `stocks`/`top10`/`bg` 三条路径早已走原生实现。
- 删除后 `sector_scan_panel.py` 不再作为对拍基准——对拍基准已固化为
  `crates/mystery-core/tests/fixtures/w501_*.json` 金标文件，不依赖脚本在线。

## 五、边界与后续

板块扫描链路已全量去 Python 桥接。Rust 仓仍保留其他面板桥接脚本
（watchlist/watch_rules/comment/stock_detail/report_context/analyze_live/market_detail/config），
属其他功能域，不在本批范围。

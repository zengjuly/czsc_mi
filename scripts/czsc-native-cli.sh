#!/usr/bin/env bash
# czsc-native-cli.sh — W534/W537：czsc-mi CLI → Rust 原生 CLI 统一入口。
#
# 用法与 czsc-mi 完全一致：  czsc-native-cli.sh <subcommand> [args...]
#
# W598：本模块编排已全量 Rust 化，Python CLI 仅保留 W525 外部数据源命令，
# 子命令分两类（不再有未知命令回退 Python 分支）：
#   1) NATIVE_CMDS（czsc_mi 本模块编排）→ mystery-server --cli <cmd> [args]
#   2) EXTERNAL_CMDS（sync / daily-rebuild / valuation-sync）+ sync-shares --from-adjustments
#      → Python（直连在线源/外部 duckdb，W525 边界保留）
#
# 环境变量：
#   MYSTERY_NATIVE_BIN  : Rust 二进制路径（默认自动探测 release > debug）
#   CZSC_MI_PY_CLI      : 外部数据源 Python CLI（默认 venv/bin/czsc-mi）
#
# W541 参数级外部源特判：sync-shares --from-adjustments 读 Financial-API 的
#   duckdb(raw_adjustment_events)，属外部数据源链路（W525 保留 Python），
#   Rust 实现暂不支持该参数，故显式放行 Python，严格模式亦不拦截。
#
# W551：sync 的 Rust 实现（native_sync::run_sync_market）仅支持 --bars-json
#   fixture 对拍，不具备生产在线取数（tdx-api / duckdb）。生产日报入口
#   daily_pipeline.sh 的 `sync --period daily --days N` 必须走 Python；
#   故把 sync 从 NATIVE_CMDS 移到 EXTERNAL_CMDS，严格模式亦放行。
#   需要 Rust fixture 对拍时直接调用 mystery-server --cli sync --bars-json ...。

set -uo pipefail
# W598-DS 修复：resolve 行业归属依赖 SqlClient::enabled() 门卫，
# CLI 子进程与服务进程(m3-rust, Environment=MYSTERY_SQL_ENABLED=1)保持同一口径。
export MYSTERY_SQL_ENABLED="${MYSTERY_SQL_ENABLED:-1}"

# 探测 Rust 二进制
BIN="${MYSTERY_NATIVE_BIN:-}"
if [ -z "$BIN" ]; then
  for c in \
    /home/ubuntu/czsc_rust_dev/rust/target/release/mystery-server \
    /home/ubuntu/czsc_rust_dev/rust/target/debug/mystery-server; do
    [ -x "$c" ] && BIN="$c" && break
  done
fi
if [ -z "$BIN" ] || [ ! -x "$BIN" ]; then
  echo "[native-cli] 未找到 mystery-server 二进制" >&2
  exit 127
fi

# 探测 Python CLI（外部数据源 / 回退用）
PY_CLI="${CZSC_MI_PY_CLI:-}"
if [ -z "$PY_CLI" ]; then
  for c in /home/ubuntu/stock/venv/bin/czsc-mi /home/ubuntu/venv/bin/czsc-mi; do
    [ -x "$c" ] && PY_CLI="$c" && break
  done
fi

# 1) Rust --cli 原生白名单（czsc_mi 本模块编排，含 E-2 第一批 scan/watch/daily）
NATIVE_CMDS="sync-major-indexes sync-shares sync-turnover audit cleanup rebuild-meta rebuild rebuild-targets minute-macd mifav-sync notify scan watch daily"

# 2) 外部数据源白名单（直连在线源，按 W525 边界保留 Python，不算回退）
# W551: sync 即 tdx-api/duckdb 在线取数，Rust 侧仅 fixture 对拍，生产放行 Python。
EXTERNAL_CMDS="sync daily-rebuild valuation-sync"

sub="${1:-}"
if [ -z "$sub" ]; then
  echo "用法: czsc-native-cli.sh <subcommand> [args...]" >&2
  exit 2
fi

# 1) 原生命令 → Rust
for c in $NATIVE_CMDS; do
  if [ "$sub" = "$c" ]; then
    # W541：sync-shares --from-adjustments 读外部 duckdb(MarketDB)，保留 Python。
    if [ "$sub" = "sync-shares" ]; then
      for a in "$@"; do
        if [ "$a" = "--from-adjustments" ]; then
          if [ -z "$PY_CLI" ] || [ ! -x "$PY_CLI" ]; then
            echo "[native-cli] sync-shares --from-adjustments 无 Python CLI 可用" >&2
            exit 127
          fi
          echo "[native-cli] sync-shares --from-adjustments → Python（W525 外部数据源，非回退）" >&2
          exec "$PY_CLI" "$@"
        fi
      done
    fi
    exec "$BIN" --cli "$@"
  fi
done

# 2) 外部数据源命令 → Python（严格模式放行，明确标注非回退）
for c in $EXTERNAL_CMDS; do
  if [ "$sub" = "$c" ]; then
    if [ -z "$PY_CLI" ] || [ ! -x "$PY_CLI" ]; then
      echo "[native-cli] 外部数据源命令 '$sub' 无 Python CLI 可用" >&2
      exit 127
    fi
    echo "[native-cli] 外部数据源命令 '$sub' → Python（W525 边界，非回退）" >&2
    exec "$PY_CLI" "$@"
  fi
done

# 3) 未知命令：W597 后 Python CLI 已裁剪至 4 条外部数据源命令，无回退目标
echo "[native-cli] 未知子命令 '$sub'（本模块编排已全量 Rust 化，外部数据源仅支持 $EXTERNAL_CMDS 与 sync-shares --from-adjustments）" >&2
exit 2

#!/usr/bin/env bash
# czsc-native-cli.sh — W534/W537：czsc-mi CLI → Rust 原生 CLI 统一入口。
#
# 用法与 czsc-mi 完全一致：  czsc-native-cli.sh <subcommand> [args...]
#
# 子命令分三类：
#   1) NATIVE_CMDS（czsc_mi 本模块编排）→ mystery-server --cli <cmd> [args]
#   2) EXTERNAL_CMDS（外部数据源取数：daily-rebuild / valuation-sync）→ Python
#      这类命令直连通达信/同花顺/Financial-API 在线源，数据源按 W525 边界保留 Python，
#      属明确的外部数据源调用，不计入「未原生化回退」，严格模式亦放行。
#   3) 其余未知命令 → 回退 Python（严格模式 MYSTERY_NATIVE_FALLBACK=0 时拦截）。
#
# 环境变量：
#   MYSTERY_NATIVE_BIN  : Rust 二进制路径（默认自动探测 release > debug）
#   CZSC_MI_PY_CLI      : 外部数据源 / 回退用的 Python CLI（默认 venv/bin/czsc-mi）
#   MYSTERY_NATIVE_FALLBACK=0 : 严格模式，仅拦截第 3 类未知命令。
#
# W551：sync 的 Rust 实现仅支持 --bars-json fixture 对拍，生产在线取数
#   （tdx-api / duckdb）须走 Python；daily_pipeline.sh 的 `sync --period daily`
#   因此改走 EXTERNAL_CMDS，严格模式亦放行。Rust fixture 对拍请直接调用
#   mystery-server --cli sync --bars-json ...。

set -uo pipefail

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
NATIVE_CMDS="sync-major-indexes sector-sync-kline sync-shares sync-turnover audit cleanup rebuild-meta rebuild rebuild-targets minute-macd mifav-sync notify scan watch daily"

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

# 3) 其余未知命令 → 回退 Python（严格模式拦截）
if [ "${MYSTERY_NATIVE_FALLBACK:-1}" = "0" ]; then
  echo "[native-cli] 子命令 '$sub' 尚未 Rust 原生化（严格模式）" >&2
  exit 2
fi
if [ -z "$PY_CLI" ] || [ ! -x "$PY_CLI" ]; then
  echo "[native-cli] 子命令 '$sub' 未覆盖且无 Python CLI 可回退" >&2
  exit 127
fi
exec "$PY_CLI" "$@"

#!/usr/bin/env bash
# czsc-native-cli.sh — W534 批次E：czsc-mi CLI → Rust 原生 CLI 统一入口（带回退）。
#
# 用法与 czsc-mi 完全一致：  czsc-native-cli.sh <subcommand> [args...]
# 翻译规则：
#   czsc-mi <cmd> [args]  →  mystery-server --cli <cmd> [args]
# 已覆盖子命令全部走 Rust（取数编排、写库、维护、分钟MACD、mifav、rebuild、日报通知）。
# 未覆盖子命令（scan/watch/daily/daily-rebuild/valuation-sync 等编排层）
# 临时回退 Python czsc-mi（E-2 补齐 Rust 编排入口后移除回退）。
#
# 环境变量：
#   MYSTERY_NATIVE_BIN  : Rust 二进制路径（默认自动探测 release > debug）
#   CZSC_MI_PY_CLI      : 回退的 Python CLI（默认 venv/bin/czsc-mi）
#   MYSTERY_NATIVE_FALLBACK=0 : 关闭回退（严格模式，未覆盖命令直接报错）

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

# 探测 Python CLI（回退用）
PY_CLI="${CZSC_MI_PY_CLI:-}"
if [ -z "$PY_CLI" ]; then
  for c in /home/ubuntu/stock/venv/bin/czsc-mi /home/ubuntu/venv/bin/czsc-mi; do
    [ -x "$c" ] && PY_CLI="$c" && break
  done
fi

# Rust --cli 已覆盖的子命令白名单
NATIVE_CMDS="sync sync-major-indexes sector-sync-kline sync-shares sync-turnover audit cleanup rebuild-meta rebuild rebuild-targets minute-macd mifav-sync notify"

sub="${1:-}"
if [ -z "$sub" ]; then
  echo "用法: czsc-native-cli.sh <subcommand> [args...]" >&2
  exit 2
fi

# 白名单匹配
is_native=0
for c in $NATIVE_CMDS; do
  [ "$sub" = "$c" ] && is_native=1 && break
done

if [ "$is_native" = "1" ]; then
  exec "$BIN" --cli "$@"
fi

# 未覆盖：回退 Python（或被禁用）
if [ "${MYSTERY_NATIVE_FALLBACK:-1}" = "0" ]; then
  echo "[native-cli] 子命令 '$sub' 尚未 Rust 原生化（严格模式）" >&2
  exit 2
fi
if [ -z "$PY_CLI" ] || [ ! -x "$PY_CLI" ]; then
  echo "[native-cli] 子命令 '$sub' 未覆盖且无 Python CLI 可回退" >&2
  exit 127
fi
exec "$PY_CLI" "$@"

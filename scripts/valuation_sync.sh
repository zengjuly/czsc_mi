#!/bin/bash
# valuation_sync.sh - W187：收盘后批量同步估值(PE/PB/PS)+股息率
#
# cron 建议 18:15（在 18:05 日K重建之后）。服务内部已拒绝盘中运行。
# 估值快照 100只/批 × 3 ≈ 3.4s；股息 corp-actions 逐票 250只 ≈ 3.5min。
# 防重入：flock 锁，避免上一轮未完又触发。

set -uo pipefail

# 路径从脚本自身位置推导，可用环境变量覆盖（多机通用，禁止硬编码绝对路径）
BASE="${CZSC_MI_ROOT:-$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)}"
STOCK_DIR="$(dirname "$BASE")"
BASE_DIR="$(dirname "$STOCK_DIR")"
# venv 位置探测：O1 在 $BASE_DIR/venv，O2/O3 在 $STOCK_DIR/venv，ALT 在 $BASE_DIR/venv
VENV_BASE="$BASE_DIR/venv"
[ ! -x "$VENV_BASE/bin/czsc-mi" ] && [ -x "$STOCK_DIR/venv/bin/czsc-mi" ] && VENV_BASE="$STOCK_DIR/venv"
# .stockrc 位置探测：O1/O2/O3 在 BASE_DIR，ALT 在 STOCK_DIR
if [ ! -f "$BASE_DIR/.stockrc" ] && [ -f "$STOCK_DIR/.stockrc" ]; then CFG_DIR="$STOCK_DIR/.stockrc"; fi

CFG="${CZSC_MI_STOCKRC:-${CFG_DIR:-$BASE_DIR/.stockrc}}"
VENV="${CZSC_MI_CLI:-$VENV_BASE/bin/czsc-mi}"
LOG="${CZSC_MI_LOG:-$BASE/logs/valuation_sync.log}"
LOCK="${CZSC_MI_LOCK:-/tmp/czsc_valuation_sync.lock}"
mkdir -p "$(dirname "$LOG")"

# 防重入
exec 9>"$LOCK"
if ! flock -n 9; then
  echo "[$(date '+%F %T')] 上一轮仍在运行，跳过" >> "$LOG"
  exit 0
fi

# 收盘时段校验：仅 15:30 之后或周末运行（与 W185 口径一致）
HHMM=$(date '+%H%M')
DOW=$(date '+%u')
if [ "$DOW" -le 5 ] && [ "$HHMM" -lt 1530 ]; then
  echo "[$(date '+%F %T')] 未收盘($HHMM)，跳过批量估值同步" >> "$LOG"
  exit 0
fi

source "${CFG}" 2>/dev/null || true
source "${VENV_BASE}/bin/activate" 2>/dev/null || true
cd "$BASE"

# 可选：ALL_MARKET=1 全市场；VALUATION_LIMIT=N 限量；SKIP_DIVIDEND=1 只刷估值
ARGS="valuation-sync"
[ "${ALL_MARKET:-0}" = "1" ] && ARGS="$ARGS --all"
[ -n "${VALUATION_LIMIT:-}" ] && ARGS="$ARGS --limit ${VALUATION_LIMIT}"
[ "${SKIP_DIVIDEND:-0}" = "1" ] && ARGS="$ARGS --skip-dividend"

echo "[$(date '+%F %T')] ===== 开始批量估值同步 ($ARGS) =====" >> "$LOG"
nice -n 5 "$VENV" $ARGS >> "$LOG" 2>&1
rc=$?
echo "[$(date '+%F %T')] 完成，rc=$rc =====" >> "$LOG"
exit "$rc"

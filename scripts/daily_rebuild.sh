#!/bin/bash
# daily_rebuild.sh - W185-C：收盘后强制重建当日日K（覆盖盘中半成品bar）
#
# cron 在收盘后触发，建议 18:05（主日报 18:00 之前/之后均可；
# 服务内部已拒绝盘中运行）。脚本本身再做一次时段校验，非收盘时段直接跳过。
#
# 流程：czsc-mi daily-rebuild → 选定股票(默认自选股) → 直连在线源重拉当日
#       日K → upsert 覆盖 SQLite（按 date 幂等）。
# 防重入：flock 锁，避免上一轮未完又触发。

set -uo pipefail

# 路径从脚本自身位置推导，可用环境变量覆盖（多机通用，禁止硬编码绝对路径）
BASE="${CZSC_MI_ROOT:-$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)}"
STOCK_DIR="$(dirname "$BASE")"
BASE_DIR="$(dirname "$STOCK_DIR")"
# venv 位置探测：O1 在 $BASE_DIR/venv，O2/O3 在 $STOCK_DIR/venv
VENV_BASE="$BASE_DIR/venv"
[ ! -x "$VENV_BASE/bin/czsc-mi" ] && [ -x "$STOCK_DIR/venv/bin/czsc-mi" ] && VENV_BASE="$STOCK_DIR/venv"
# .stockrc 位置探测：O1/O2/O3 在 BASE_DIR，ALT 在 STOCK_DIR
if [ ! -f "$BASE_DIR/.stockrc" ] && [ -f "$STOCK_DIR/.stockrc" ]; then CFG_DIR="$STOCK_DIR/.stockrc"; fi

CFG="${CZSC_MI_STOCKRC:-${CFG_DIR:-$BASE_DIR/.stockrc}}"
VENV="${CZSC_MI_CLI:-$VENV_BASE/bin/czsc-mi}"
LOG="${CZSC_MI_LOG:-$BASE/logs/daily_rebuild.log}"
LOCK="${CZSC_MI_LOCK:-/tmp/czsc_daily_rebuild.lock}"
mkdir -p "$(dirname "$LOG")"

# 防重入
exec 9>"$LOCK"
if ! flock -n 9; then
  echo "[$(date '+%F %T')] 上一轮仍在运行，跳过" >> "$LOG"
  exit 0
fi

# 收盘时段校验：仅 15:30 之后或周末运行（与 calendar 15:30 口径一致）
HHMM=$(date '+%H%M')
DOW=$(date '+%u')
if [ "$DOW" -le 5 ] && [ "$HHMM" -lt 1530 ]; then
  echo "[$(date '+%F %T')] 未收盘($HHMM)，跳过当日日K重建" >> "$LOG"
  exit 0
fi

source "${CFG}" 2>/dev/null || true
source "${VENV_BASE}/bin/activate" 2>/dev/null || true
cd "$BASE"

# 可选：ALL_MARKET=1 全市场重建；REBUILD_DATE=YYYY-MM-DD 指定交易日；REBUILD_LIMIT=N 限量
ARGS="daily-rebuild"
[ "${ALL_MARKET:-0}" = "1" ] && ARGS="$ARGS --all"
[ -n "${REBUILD_DATE:-}" ] && ARGS="$ARGS --date ${REBUILD_DATE}"
[ -n "${REBUILD_LIMIT:-}" ] && ARGS="$ARGS --limit ${REBUILD_LIMIT}"

echo "[$(date '+%F %T')] ===== 开始当日日K重建 ($ARGS) =====" >> "$LOG"
nice -n 5 "$VENV" $ARGS >> "$LOG" 2>&1
rc=$?
echo "[$(date '+%F %T')] 完成，rc=$rc =====" >> "$LOG"
exit "$rc"

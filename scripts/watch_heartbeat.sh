#!/bin/bash
# watch_heartbeat.sh - W164 观测条件周期分频心跳（统一入口）
#
# cron 高频触发（建议 1,31 9-15 * * 1-5 + 0 18 * * 1-5），脚本调用
# `czsc-mi watch check --schedule`，由 Python 侧 watch_schedule.due_periods()
# 精确判断此刻是否有某周期 K 线刚完整；非触发时刻快速 no-op，不评估不通知。
#
# 触发时刻（北京时间）：
#   30m : 10:01 10:31 11:01 11:31 13:31 14:01 14:31 15:01
#   60m : 10:31 11:31 14:01 15:01
#   daily: 18:00（工作日，日报同步后）；weekly 仅周五 18:00
# 通知去重由 CLI 内部保证：同一规则同一自然日首次命中才发飞书。
#
# 防重入：flock 锁。失败不阻塞（退出 0）。

set -uo pipefail

# 路径从脚本自身位置推导（O1/O2/ALT 通用，禁止硬编码绝对路径）
BASE="${CZSC_MI_ROOT:-$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)}"
STOCK_DIR="$(dirname "$BASE")"
BASE_DIR="$(dirname "$STOCK_DIR")"
VENV_BASE="$BASE_DIR/venv"
[ ! -x "$VENV_BASE/bin/czsc-mi" ] && [ -x "$STOCK_DIR/venv/bin/czsc-mi" ] && VENV_BASE="$STOCK_DIR/venv"
if [ ! -f "$BASE_DIR/.stockrc" ] && [ -f "$STOCK_DIR/.stockrc" ]; then CFG_DIR="$STOCK_DIR/.stockrc"; fi

CFG="${CZSC_MI_STOCKRC:-${CFG_DIR:-$BASE_DIR/.stockrc}}"
CLI="${CZSC_MI_CLI:-$VENV_BASE/bin/czsc-mi}"
LOG="${CZSC_MI_WATCH_LOG:-$BASE/logs/watch_heartbeat.log}"
LOCK="${CZSC_MI_WATCH_LOCK:-/tmp/czsc_watch_heartbeat.lock}"
mkdir -p "$(dirname "$LOG")"

exec 9>"$LOCK"
if ! flock -n 9; then
  echo "[$(date '+%F %T')] 上一轮仍在运行，跳过" >> "$LOG"
  exit 0
fi

source "$CFG" 2>/dev/null || true
cd "$BASE"

OUT="$("$CLI" watch check --schedule 2>&1)"
echo "[$(date '+%F %T')] $OUT" >> "$LOG"
exit 0

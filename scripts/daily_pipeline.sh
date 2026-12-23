#!/usr/bin/env bash
# daily_pipeline.sh - 每日一条龙：同步 → 日报（自选）；全市场扫描可选（005.md 分离）
#
# 路径全部从脚本自身位置推导 + 环境变量覆盖；禁止任何本机绝对路径硬编码。
#
# 用法:
#   scripts/daily_pipeline.sh
# 可覆盖:
#   VENV / CZSC_MI_ROOT / MYSTERY_DB_PATH / MYSTERY_OUTPUT_DIR
#   THS_FUYAO_SCRIPT / THS_MARKETDB_DIR / TDX_API_URL / TDX_VIPDOC_DIR
#   RUN_MARKET_SCAN（默认 0：不跑全市场扫描；=1 时用 SCAN_LIMIT 只数）
#   SCAN_LIMIT
#   RUN_DATA_AUDIT（W81 默认 0：不跑数据质量审计；=1 时 czsc-mi audit 一次，
#     生产库约 4 分钟，超时 DATA_AUDIT_TIMEOUT 秒可配，失败不阻塞主流程）
#   RUN_CLEANUP（W101 默认 1：随管线定时清理历史数据；=0 关闭，
#     超时 CLEANUP_TIMEOUT 秒可配，策略由 MYSTERY_CLEAN_* env 控制，失败不阻塞）
#   SYNC_DAYS（W115 默认 30：日线同步回看天数。本地 DuckDB 已有 10 年历史、
#     SQLite 已灌满，日常只需小天数增量；365 全量在 951M 小内存机上会 OOM。
#     新系统首次建库后如需补历史，可临时设 SYNC_DAYS=365 单独手动跑一次）
set -euo pipefail
# W41：锁死北京时区——脚本用 date '+%F' 给 sync-turnover 传当日日期，
# 机器 TZ 若是 UTC 会错一天。
export TZ=Asia/Shanghai
# 路径从脚本自身位置推导，可用环境变量覆盖（O1/O2 通用，禁止硬编码绝对路径）
ROOT="${CZSC_MI_ROOT:-$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)}"
STOCK_DIR="$(dirname "$ROOT")"
BASE_DIR="$(dirname "$STOCK_DIR")"
# venv 位置探测：O1 在 $BASE_DIR/venv，O2 在 $STOCK_DIR/venv；兼容两机布局差异
VENV_BASE="$BASE_DIR/venv"
[ ! -x "$VENV_BASE/bin/czsc-mi" ] && [ -x "$STOCK_DIR/venv/bin/czsc-mi" ] && VENV_BASE="$STOCK_DIR/venv"

# W151: .stockrc 双位置探测（zz/O1/O2 在 BASE_DIR，ALT 在 STOCK_DIR）
if [ ! -f "$BASE_DIR/.stockrc" ] && [ -f "$STOCK_DIR/.stockrc" ]; then CFG_DIR="$STOCK_DIR/.stockrc"; fi
source "${CZSC_MI_STOCKRC:-${CFG_DIR:-$BASE_DIR/.stockrc}}"
source "${VENV:-$VENV_BASE}/bin/activate"
cd "$ROOT"
# W541：统一 CLI 入口——.stockrc 的 CZSC_MI_CLI 指向 Rust 原生包装器
# （czsc-native-cli.sh）；未配置的机器回退 Python CLI，保证老环境兼容。
CLI="${CZSC_MI_CLI:-$VENV_BASE/bin/czsc-mi}"

export MYSTERY_DB_PATH="${MYSTERY_DB_PATH:-$STOCK_DIR/data/db/mystery_cache.db}"
# W598-DS 修复：resolve 行业归属（stock_primary_industry）被 SqlClient::enabled() 门卫
# 短路导致扫描 sector 区退化为同花顺概念名/「通达信88」残留——管线 shell 拉起的
# CLI 子进程必须与服务进程(m3-rust)同一开关口径。
export MYSTERY_SQL_ENABLED="${MYSTERY_SQL_ENABLED:-1}"
export MYSTERY_SQL_URL="${MYSTERY_SQL_URL:-http://127.0.0.1:18610/sql}"
# 两个缠论开关显式声明（W20）：结构展示默认开，混合分默认关（综合分=Mystery 1.22.30）
export MYSTERY_CHAN_ENABLED="${MYSTERY_CHAN_ENABLED:-1}"
export MYSTERY_CHAN_SCORE="${MYSTERY_CHAN_SCORE:-0}"
export THS_FUYAO_SCRIPT="${THS_FUYAO_SCRIPT:-$STOCK_DIR/Financial-API/python/toolkit/fuyao/scripts/fuyao.py}"
export THS_MARKETDB_DIR="${THS_MARKETDB_DIR:-$STOCK_DIR/Financial-API/data}"

SYNC_DAYS="${SYNC_DAYS:-30}"
echo "[daily_pipeline] 1/5 同步行情（日线最近 ${SYNC_DAYS} 天，W116 快速通道单次增量）..."
# W116：快速通道已把逐股循环降到近乎 0（单次 sync 实测 55s、无 OOM），
# W115 分批脚本 sync_batched.sh 在 W597 清理时因引用已删的
# mystery.services.analyze 而移除，本管线只走单次 sync。
nice -n 5 "$CLI" sync --period daily --days "${SYNC_DAYS}" || { rc=$?
  if [ "$rc" -eq 3 ]; then
    echo "[daily_pipeline] 已有 sync 任务进行中（W49 写库互斥），本管线让路退出"
  fi
  exit "$rc"; }

# W598：sector_kline 唯一写入者为 17:45 cron 的 docs/sync_industry_kline.py
#（tdx-api 通达信源，61 个 880/881 板块，符合 W579/W565 口径）；
# 原 fuyao/ths 通道 sector-sync-kline 已移除，避免同花顺源污染通达信板块。

# W586 自选指数日线（399967.SZ 等非宽基深证指数）：走 tdx-web /api/index/all，
# 补 sector/major 两条链路都不覆盖的自选指数，保证 scan 前台行情最新。失败不阻塞。
echo "[daily_pipeline] 2.5/5 同步自选指数日K（sync_watch_index_daily）..."
_SYNC_WATCH_IDX="$(dirname "${BASH_SOURCE[0]}")/sync_watch_index_daily.py"
if /home/ubuntu/stock/venv/bin/python "$_SYNC_WATCH_IDX" --days 60; then \
  echo "[daily_pipeline] 自选指数日K同步完成"; else \
  echo "[daily_pipeline] ⚠️ 自选指数日K同步失败（不阻塞主流程）"; fi

# W26c（007.md）股本事件触发重拉：本地 MarketDB raw_adjustment_events 筛
# 送转/增发事件票，无事件零 HTTP 秒回（可安全每日跑）；有事件只重拉命中票，
# 事件票即使股本变化 ≤3% 也写新 as_of 锚点。周对账（3% 门槛）仍单独 cron。
# W27b（008.md P3）：2/3 步失败仍不阻塞 scan，但退出码写入 pipeline_status.json
# （报告目录），日报页脚与飞书正文读取展示，不再静默。
STATUS_JSON="${MYSTERY_REPORT_DIR:-$(pwd)/output}/pipeline_status.json"
mkdir -p "$(dirname "${STATUS_JSON}")"
SHARES_OK=fail; TURNOVER_OK=fail
# W598-DS 修复：W598 第3步移除管线内 sector-sync-kline 后 SECTOR_OK 恒为 fail，
# 导致日报/飞书永远显示「DEGRADED 板块K线 未成功」。sector_kline 唯一写入者为
# 17:45 cron 的 docs/sync_industry_kline.py（tdx-api），此处只验库内新鲜度。
SECTOR_OK=fail
_SECTOR_MAX="$(/home/ubuntu/stock/venv/bin/python -c "
import sqlite3, os
c = sqlite3.connect(os.environ.get('MYSTERY_DB_PATH', '$STOCK_DIR/data/db/mystery_cache.db'))
print(c.execute('SELECT MAX(trade_date) FROM sector_kline').fetchone()[0] or '')" 2>/dev/null || true)"
if [ "$_SECTOR_MAX" = "$(date '+%F')" ]; then SECTOR_OK=ok; fi
echo "[daily_pipeline] 3/5 除权事件股本重拉（无事件零 HTTP）..."
if "$CLI" sync-shares --from-adjustments; then SHARES_OK=ok; else \
  echo "[daily_pipeline] ⚠️ sync-shares --from-adjustments 失败（不阻塞主流程）"; fi

# W22 换手派生：纯本地（读股本快照 → 回算当日空 turn + ≤5日洞），不打 HTTP。
# 股本快照本身低频：每周单独 cron 跑 `czsc-mi sync-shares --watchlist`
#（全市场加 --force），不进 18:00 主链。`--backfill-days` 只挂 CLI 手动，不进管线。
echo "[daily_pipeline] 4/5 回算换手率（turn IS NULL → calc_float/ffill）..."
if "$CLI" sync-turnover --date "$(date '+%F')"; then TURNOVER_OK=ok; else \
  echo "[daily_pipeline] ⚠️ sync-turnover 失败（不阻塞主流程）"; fi

# W81（可选）数据质量审计：换手全 0 / OHLC 异常 / 重复主键告警。
# 默认关（生产库 900 万行全量约 4 分钟）；RUN_DATA_AUDIT=1 开启，
# 结果写 <报告目录>/audit_日期.log，摘要进 pipeline_status.json，失败不阻塞。
AUDIT_OK=skip
if [ "${RUN_DATA_AUDIT:-0}" = "1" ]; then
  echo "[daily_pipeline] 4.5/5 数据质量审计（audit，RUN_DATA_AUDIT=1）..."
  AUDIT_LOG="$(dirname "${STATUS_JSON}")/audit_$(date '+%F').log"
  if timeout "${DATA_AUDIT_TIMEOUT:-900}" "$CLI" audit --period daily \
      > "${AUDIT_LOG}" 2>&1; then
    AUDIT_OK=ok
    grep -E "重复主键|收盘价|OHLC|额缺失|跳空|换手缺失" "${AUDIT_LOG}" \
      | sed 's/^/[audit] /' || true
    grep -q "疑似数据源" "${AUDIT_LOG}" && AUDIT_OK=warn
  else
    AUDIT_OK=fail
    echo "[daily_pipeline] ⚠️ audit 失败/超时（不阻塞主流程），日志: ${AUDIT_LOG}"
  fi
fi

# W27b：状态落地（scan --report 页脚与 feishu_notify 读取同一文件）
cat > "${STATUS_JSON}" <<EOF
{"date": "$(date '+%F')", "sector_kline_sync": "${SECTOR_OK}", "shares_refresh": "${SHARES_OK}", "turnover_derive": "${TURNOVER_OK}", "data_audit": "${AUDIT_OK}"}
EOF

echo "[daily_pipeline] 5/5 后台扫描自选股（落 scan_jobs/scan_results）+ 生成日报（Excel/HTML）..."
# W17：从 `daily --watchlist`（只出报告不落库）改为 `scan --watchlist --report`——
# 自选股走 scan_market 落库，Web 真三振池/扫描页可查，同时生成 Excel/HTML 日报
# （文件名与 daily 一致，飞书 xlsx 链接与 git push 段无需改动）。
"$CLI" scan --watchlist --report

# 全市场扫描（可选，默认关）：真三振池页面只读 latest_scan_job，
# 不要用自选扫描冒充全市场；缺 job 时页面提示手动跑 scan --limit。
if [ "${RUN_MARKET_SCAN:-0}" = "1" ]; then
  echo "[daily_pipeline] 全市场扫描（写 scan_jobs/scan_results）..."
  "$CLI" scan --limit "${SCAN_LIMIT:-100}"
fi

# W156 定制观测条件检测（W164 周期分频）：本步骤在收盘同步后执行（时刻不固定），显式按
# 周期评估——每天评估 daily；仅周五（date +%u=5）额外评估 weekly（周末 K 才完整）。
# 30m/60m 由盘中 watch_heartbeat.sh 心跳负责，避免用未收完的周K/半成品误报。
# 命中且当日首次时飞书通知（附触发周期与观测理由）。默认开（RUN_WATCH_CHECK=0 关闭）；不阻塞主流程。
WATCH_OK=skip
if [ "${RUN_WATCH_CHECK:-1}" = "1" ]; then
  echo "[daily_pipeline] 5.5/5 定制观测条件检测（watch check：daily[+周五weekly]）..."
  WATCH_LOG="$(dirname "${STATUS_JSON}")/watch_check_$(date '+%F').log"
  WATCH_PERIODS="--period daily"
  case "$(date +%u)" in 5) WATCH_PERIODS="${WATCH_PERIODS} --period weekly";; esac
  if timeout "${WATCH_CHECK_TIMEOUT:-600}" "$CLI" watch check ${WATCH_PERIODS} > "${WATCH_LOG}" 2>&1; then
    WATCH_OK=ok
    grep -E "命中|成立|通知|检测" "${WATCH_LOG}" | tail -20 | sed 's/^/[watch] /' || true
  else
    WATCH_OK=fail
    echo "[daily_pipeline] ⚠️ watch check 失败/超时（不阻塞主流程），日志: ${WATCH_LOG}"
  fi
  # 回写 watch_check 字段供 Web/飞书观测（与主 STATUS_JSON 同一文件）
  if [ -f "${STATUS_JSON}" ]; then
    "${VENV:-$VENV_BASE}/bin/python" - "${STATUS_JSON}" "${WATCH_OK}" <<'PYEOF' 2>/dev/null || true
import json, sys
p, val = sys.argv[1], sys.argv[2]
try:
    d = json.load(open(p, encoding="utf-8"))
    d["watch_check"] = val
    json.dump(d, open(p, "w", encoding="utf-8"), ensure_ascii=False)
except Exception:
    pass
PYEOF
  fi
fi

# W101 定时清理历史数据（默认随管线每日跑，失败不阻塞主流程）。
# 放在扫描之后：确保只清理"已完成"的旧 job，刚写的 job 在保留期内不会被删。
# 策略 env：MYSTERY_CLEAN_SCAN_DAYS(30)/REPLAY_DAYS(180)/CACHE_DAYS(30)/
#           KLINE_CAP(2000)/VACUUM_RATIO(0.15)；均可用 CLI 参数覆盖。
# VACUUM 仅当空闲页占比超阈值才触发（低峰期、锁库数分钟），日常多为跳过。
CLEANUP_OK=skip
if [ "${RUN_CLEANUP:-1}" = "1" ]; then
  echo "[daily_pipeline] 5.6/5 清理历史数据（过期扫描/陈旧缓存/冗余日K + 阈值VACUUM）..."
  CLEANUP_LOG="$(dirname "${STATUS_JSON}")/cleanup_$(date '+%F').log"
  if timeout "${CLEANUP_TIMEOUT:-900}" "$CLI" cleanup --apply > "${CLEANUP_LOG}" 2>&1; then
    CLEANUP_OK=ok
    grep -E "扫描历史|陈旧缓存|冗余日K|VACUUM" "${CLEANUP_LOG}" | sed 's/^/[cleanup] /' || true
  else
    CLEANUP_OK=fail
    echo "[daily_pipeline] ⚠️ cleanup 失败/超时（不阻塞主流程），日志: ${CLEANUP_LOG}"
  fi
  # 清理在 4.5 步写状态之后才跑完，这里回写 history_cleanup 字段供 Web/飞书观测
  if [ -f "${STATUS_JSON}" ]; then
    "${VENV:-$VENV_BASE}/bin/python" - "${STATUS_JSON}" "${CLEANUP_OK}" <<'PYEOF' 2>/dev/null || true
import json, sys
p, val = sys.argv[1], sys.argv[2]
try:
    d = json.load(open(p, encoding="utf-8"))
    d["history_cleanup"] = val
    json.dump(d, open(p, "w", encoding="utf-8"), ensure_ascii=False)
except Exception:
    pass
PYEOF
  fi
fi

echo "[daily_pipeline] ✅ 完成"

# 报告入 git（xlsx 经 GitHub raw 链接发给用户；失败不阻塞主流程）
REPORT_GIT_DIR="${MYSTERY_REPORT_DIR:-$STOCK_DIR/output}"
git -C "${REPORT_GIT_DIR}" add -A 2>/dev/null || true
git -C "${REPORT_GIT_DIR}" commit -m "daily report $(date +%Y%m%d)" 2>/dev/null || true
git -C "${REPORT_GIT_DIR}" push origin main 2>/dev/null \
  || echo "[daily_pipeline] ⚠️ git push 失败（报告仍在本地 ${REPORT_GIT_DIR}）"

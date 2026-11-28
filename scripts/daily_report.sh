#!/usr/bin/env bash
# daily_report.sh - 纯命令行：同步 → 生成日报到 stock/output → 输出 xlsx 路径供 agent 发送
set -uo pipefail
# 路径从脚本自身位置推导，可用环境变量覆盖（O1/O2 通用，禁止硬编码绝对路径）
BASE="${CZSC_MI_ROOT:-$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)}"
STOCK_DIR="$(dirname "$BASE")"
BASE_DIR="$(dirname "$STOCK_DIR")"
# venv 位置探测：O1 在 $BASE_DIR/venv，O2 在 $STOCK_DIR/venv；兼容两机布局差异
VENV_BASE="$BASE_DIR/venv"
[ ! -x "$VENV_BASE/bin/czsc-mi" ] && [ -x "$STOCK_DIR/venv/bin/czsc-mi" ] && VENV_BASE="$STOCK_DIR/venv"

# W151: .stockrc 双位置探测（zz/O1/O2 在 BASE_DIR，ALT 在 STOCK_DIR）
if [ ! -f "$BASE_DIR/.stockrc" ] && [ -f "$STOCK_DIR/.stockrc" ]; then CFG_DIR="$STOCK_DIR/.stockrc"; fi
source "${CZSC_MI_STOCKRC:-${CFG_DIR:-$BASE_DIR/.stockrc}}"
export VENV="${VENV:-$VENV_BASE}"
export MYSTERY_DB_PATH="${MYSTERY_DB_PATH:-$STOCK_DIR/data/db/mystery_cache.db}"
export THS_FUYAO_SCRIPT="${THS_FUYAO_SCRIPT:-$STOCK_DIR/Financial-API/python/toolkit/fuyao/scripts/fuyao.py}"
export THS_MARKETDB_DIR="${THS_MARKETDB_DIR:-$STOCK_DIR/Financial-API/data}"
export MYSTERY_REPORT_DIR="${MYSTERY_REPORT_DIR:-$STOCK_DIR/output}"
export HITHINK_FINANCE_API_KEY=$(grep hithink_api_key "$BASE/config/config.yaml" | awk '{print $2}')

cd "$BASE"
source ${VENV}/bin/activate

# 1) 同步行情
czsc-mi sync --period daily --days 365

# 2) 生成日报
czsc-mi daily --watchlist

# 3) 找到今天的 xlsx 并 git 推送
TODAY=$(date +%Y%m%d)
XLSX="${MYSTERY_REPORT_DIR}/每日股票分析报告_${TODAY}.xlsx"
HTML="${MYSTERY_REPORT_DIR}/每日股票分析报告_${TODAY}.html"

cd "$STOCK_DIR/output"
for f in "$XLSX" "$HTML"; do
  if [ -f "$f" ]; then
    git add "$f" || true
  fi
done
git commit -m "daily report ${TODAY}" --allow-empty || true
git push origin main

if [ ! -f "$XLSX" ]; then
  echo "ERROR: xlsx not found" >&2
  exit 1
fi

XLSX_URL="https://github.com/zengjuly/misteryresult/blob/main/每日股票分析报告_${TODAY}.xlsx"

# 发送飞书消息（interactive card 格式，链接可点击）
# W191：扫描/日报走 scan 独立机器人；scan 专属 env/文件 > 内置默认
SCAN_WEBHOOK_DEFAULT="https://open.feishu.cn/open-apis/bot/v2/hook/63b6ae47-72ca-4f08-9d4c-6c40e0260a0f"
WEBHOOK_FILE="${HOME}/.config/czsc_mi/feishu_webhook_scan"
WEBHOOK="$(printenv FEISHU_WEBHOOK_SCAN 2>/dev/null | tr -d '[:space:]')"
if [ -z "$WEBHOOK" ] && [ -f "$WEBHOOK_FILE" ]; then
  WEBHOOK="$(cat "$WEBHOOK_FILE" | tr -d '[:space:]')"
fi
if [ -z "$WEBHOOK" ]; then
  WEBHOOK="$SCAN_WEBHOOK_DEFAULT"
fi
if [ -n "$WEBHOOK" ]; then
  if [ -n "$WEBHOOK" ]; then
    curl -s -X POST "$WEBHOOK" \
      -H 'Content-Type: application/json' \
      -d "{
        \"msg_type\": \"interactive\",
        \"card\": {
          \"header\": {
            \"title\": {\"tag\": \"plain_text\", \"content\": \"📊 每日股票分析报告 ${TODAY}\"},
            \"template\": \"green\"
          },
          \"elements\": [{
            \"tag\": \"markdown\",
            \"content\": \"✅ 分析报告已生成\\n\\n📥 [点击下载 xlsx 报告](${XLSX_URL})\"
          }]
        }
      }"
    echo ""
    echo "飞书消息已发送"
  fi
fi

echo "📊 每日股票分析报告已完成（${TODAY}）"
echo "下载链接: ${XLSX_URL}"

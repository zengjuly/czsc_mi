#!/usr/bin/env bash
# restart_rust_server.sh - O3 上 Rust mystery-server（18620）的正确启停脚本
#
# 背景（W554）：2026-12-08 W553 重启时用裸 nohup 漏带 MYSTERY_SQL_ENABLED=1 /
# MYSTERY_SQL_URL，导致 /api/indices 503（st.sql.enabled()=false）。
# 2026-12-09 进一步发现 systemd-run --collect 瞬态 unit 会随 SSH 会话回收，
# 故改为持久化 m3-rust.service（~/.config/systemd/user/，Restart=always + 开机自启）。
# 同日又发现 user manager 因 loginctl linger=no 随 SSH 会话销毁（nginx 502 空窗），
# 已 sudo loginctl enable-linger ubuntu 固化；本脚本 check 会校验 linger=yes。
# W555：再漏带 MYSTERY_WRITE_ENABLED=1，导致所有写接口（观测检测/规则CRUD/自选股增删）403。
# 该变量已写入 m3-rust.service，本脚本 check 强制校验 write_enabled=true。
# 本脚本只做 systemctl 封装 + 健康检查，杜绝再漏环境变量与会话回收。
#
# 用法:
#   scripts/restart_rust_server.sh restart   # 重启（重编二进制后）
#   scripts/restart_rust_server.sh stop
#   scripts/restart_rust_server.sh start
#   scripts/restart_rust_server.sh status
#   scripts/restart_rust_server.sh check     # 健康检查（sql_enabled + write_enabled + linger）
set -euo pipefail

UNIT="m3-rust.service"
GW="mystery-sql-gateway.service"
PORT="${MYSTERY_RUST_PORT:-18620}"
SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
UNIT_TEMPLATE="$SCRIPT_DIR/m3-rust.service"
UNIT_TARGET="$HOME/.config/systemd/user/$UNIT"

# 关键变量体检清单（缺任一即静默降级/故障）。敏感 webhook/key 不在其中——
# 它们走 ~/.config/czsc_mi 文件或 CLI 子进程 .stockrc，不进 git、不进 systemd env。
# 格式：变量名|缺失后果
REQUIRED_VARS=(
  "MYSTERY_RUST_PORT|端口"
  "MYSTERY_SQL_ENABLED|SQL 网关开关(缺则 indices/analysis 503)"
  "MYSTERY_SQL_URL|SQL 网关地址"
  "MYSTERY_WRITE_ENABLED|写开关(缺则观测检测/规则CRUD/自选股写 403)"
  "MYSTERY_WEB_DIR|前端静态目录"
  "MYSTERY_DB_PATH|数据库路径"
  "MYSTERY_OUTPUT_DIR|报告输出目录"
  "MYSTERY_LOG_DIR|日志目录"
  "MYSTERY_REPO_DIR|原版项目根"
  "MYSTERY_WATCHLIST|自选股数据文件"
  "MYSTERY_CLI_PATH|Python CLI 路径"
  "CZSC_MI_ROOT|mifav 项目根"
  "XDG_RUNTIME_DIR|systemd-run 用户总线"
  "MYSTERY_SERVER_NAME|飞书消息前缀"
  "MYSTERY_WEB_BASE_URL|报告链接(缺则 fallback 到 O2 域名)"
  "MI_FAV_INSTANCE|mi_fav 自动同步实例"
  "MI_FAV_STOCKRC|mi_fav 自动同步 .stockrc 定位"
  "MI_FAV_SYNC_CONFIG|mi_fav 同步配置路径"
  "THS_FUYAO_SCRIPT|同花顺在线源脚本"
  "THS_FUYAO_PYTHON|同花顺在线源解释器"
)

ensure_unit() {
  # unit 模板纳入仓库（scripts/m3-rust.service），含 SQL/WRITE 等全部环境变量。
  # 每次 restart/start 用模板覆盖，杜绝手工改 unit 漏带变量（W554/W555 三次踩坑）。
  [ -f "$UNIT_TEMPLATE" ] || { echo "❌ 找不到 unit 模板 $UNIT_TEMPLATE" >&2; return 1; }
  mkdir -p "$(dirname "$UNIT_TARGET")"
  if ! cmp -s "$UNIT_TEMPLATE" "$UNIT_TARGET"; then
    echo "同步 unit 模板 → $UNIT_TARGET ..."
    cp "$UNIT_TEMPLATE" "$UNIT_TARGET"
    systemctl --user daemon-reload
    systemctl --user enable "$UNIT" >/dev/null 2>&1 || true
  fi
}

ensure_gateway() {
  # linger=no 时 user manager 会随最后一个 SSH 会话销毁，m3-rust/gateway 一并被杀，
  # nginx 代理到 18620 即 502。必须是 yes 才能跨会话常驻。
  local linger
  linger=$(loginctl show-user "$(id -un)" -p Linger --value 2>/dev/null || echo "no")
  if [ "$linger" != "yes" ]; then
    echo "⚠️ loginctl linger=$linger（服务会随 SSH 会话退出）→ 尝试 sudo 开启 ..."
    sudo -n loginctl enable-linger "$(id -un)" 2>/dev/null \
      && echo "✅ linger 已开启" || echo "❌ 开启失败，请手动 sudo loginctl enable-linger $(id -un)" >&2
  fi
  if ! systemctl --user is-active --quiet "$GW"; then
    echo "拉起 SQL 网关 $GW ..."
    systemctl --user start "$GW"
  fi
}

do_check() {
  local pid
  pid=$(systemctl --user show -p MainPID --value "$UNIT" 2>/dev/null || echo 0)
  echo "MainPID=${pid:-0}"
  [ "${pid:-0}" -gt 0 ] || { echo "❌ $UNIT 未运行" >&2; return 1; }
  echo "环境变量体检（${#REQUIRED_VARS[@]} 项关键变量）:"
  local envs miss=0
  envs=$(tr '\0' '\n' < "/proc/$pid/environ" 2>/dev/null || true)
  local item key desc val
  for item in "${REQUIRED_VARS[@]}"; do
    key="${item%%|*}"; desc="${item#*|}"
    val=$(echo "$envs" | grep -E "^${key}=" | head -1 | cut -d= -f2- || true)
    if [ -n "$val" ]; then
      echo "  ✅ $key=$val"
    else
      echo "  ❌ $key 缺失（$desc）" >&2
      miss=$((miss+1))
    fi
  done
  echo "  ── 敏感项（文件 fallback，不进 systemd env）──"
  for f in /home/ubuntu/.config/czsc_mi/feishu_webhook /home/ubuntu/.config/czsc_mi/feishu_webhook_watch; do
    [ -f "$f" ] && echo "  ✅ 存在 $(basename "$f")" || echo "  ⚠️  缺失 $(basename "$f")（走代码默认）"
  done
  [ "$miss" -eq 0 ] || { echo "❌ 关键环境变量缺失 $miss 项（unit 模板与运行态不一致，请 restart）" >&2; return 1; }
  local linger
  linger=$(loginctl show-user "$(id -un)" -p Linger --value 2>/dev/null || echo "no")
  echo "loginctl linger=$linger $([ "$linger" = "yes" ] && echo '✅' || echo '❌ 服务会随 SSH 会话退出')"
  echo "健康检查:"
  local body
  body=$(curl -s --max-time 5 "http://127.0.0.1:$PORT/api/health" 2>/dev/null || true)
  echo "  $body"
  echo "$body" | grep -q '"sql_enabled":true' \
    && echo "✅ sql_enabled=true" || { echo "❌ sql_enabled 非 true（/api/indices 会 503）" >&2; return 1; }
  echo "$body" | grep -q '"write_enabled":true' \
    && echo "✅ write_enabled=true" || { echo "❌ write_enabled 非 true（观测检测/规则CRUD/自选股写会 403）" >&2; return 1; }
  local code
  code=$(curl -s -o /dev/null -w '%{http_code}' --max-time 5 "http://127.0.0.1:$PORT/" 2>/dev/null || true)
  echo "  首页 HTTP $code"
}

case "${1:-restart}" in
  restart)
    ensure_unit; ensure_gateway
    echo "重启 $UNIT ..."
    systemctl --user restart "$UNIT"
    sleep 3
    do_check ;;
  stop)    systemctl --user stop "$UNIT"; echo "已停止 $UNIT" ;;
  start)   ensure_unit; ensure_gateway; systemctl --user start "$UNIT"; sleep 3; do_check ;;
  status)  systemctl --user status "$UNIT" --no-pager 2>/dev/null | grep -E 'Active:|PID:' || true; do_check ;;
  check)   do_check ;;
  *) echo "用法: $0 {restart|stop|start|status|check}" >&2; exit 1 ;;
esac

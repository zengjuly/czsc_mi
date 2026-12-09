#!/usr/bin/env bash
# restart_rust_server.sh - O3 上 Rust mystery-server（18620）的正确启停脚本
#
# 背景（W554）：2026-12-08 W553 重启时用裸 nohup 漏带 MYSTERY_SQL_ENABLED=1 /
# MYSTERY_SQL_URL，导致 /api/indices 503（st.sql.enabled()=false）。
# 2026-12-09 进一步发现 systemd-run --collect 瞬态 unit 会随 SSH 会话回收，
# 故改为持久化 m3-rust.service（~/.config/systemd/user/，Restart=always + 开机自启）。
# 同日又发现 user manager 因 loginctl linger=no 随 SSH 会话销毁（nginx 502 空窗），
# 已 sudo loginctl enable-linger ubuntu 固化；本脚本 check 会校验 linger=yes。
# 本脚本只做 systemctl 封装 + 健康检查，杜绝再漏环境变量与会话回收。
#
# 用法:
#   scripts/restart_rust_server.sh restart   # 重启（重编二进制后）
#   scripts/restart_rust_server.sh stop
#   scripts/restart_rust_server.sh start
#   scripts/restart_rust_server.sh status
#   scripts/restart_rust_server.sh check     # 健康检查（含 sql_enabled）
set -euo pipefail

UNIT="m3-rust.service"
GW="mystery-sql-gateway.service"
PORT="${MYSTERY_RUST_PORT:-18620}"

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
  echo "环境变量:"
  tr '\0' '\n' < "/proc/$pid/environ" 2>/dev/null \
    | grep -E 'MYSTERY_(SQL|RUST_PORT|WEB_DIR|DB_PATH)' | sort || true
  local linger
  linger=$(loginctl show-user "$(id -un)" -p Linger --value 2>/dev/null || echo "no")
  echo "loginctl linger=$linger $([ "$linger" = "yes" ] && echo '✅' || echo '❌ 服务会随 SSH 会话退出')"
  echo "健康检查:"
  local body
  body=$(curl -s --max-time 5 "http://127.0.0.1:$PORT/api/health" 2>/dev/null || true)
  echo "  $body"
  echo "$body" | grep -q '"sql_enabled":true' \
    && echo "✅ sql_enabled=true" || { echo "❌ sql_enabled 非 true（/api/indices 会 503）" >&2; return 1; }
  local code
  code=$(curl -s -o /dev/null -w '%{http_code}' --max-time 5 "http://127.0.0.1:$PORT/" 2>/dev/null || true)
  echo "  首页 HTTP $code"
}

case "${1:-restart}" in
  restart)
    ensure_gateway
    echo "重启 $UNIT ..."
    systemctl --user restart "$UNIT"
    sleep 3
    do_check ;;
  stop)    systemctl --user stop "$UNIT"; echo "已停止 $UNIT" ;;
  start)   ensure_gateway; systemctl --user start "$UNIT"; sleep 3; do_check ;;
  status)  systemctl --user status "$UNIT" --no-pager 2>/dev/null | grep -E 'Active:|PID:' || true; do_check ;;
  check)   do_check ;;
  *) echo "用法: $0 {restart|stop|start|status|check}" >&2; exit 1 ;;
esac

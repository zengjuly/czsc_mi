#!/usr/bin/env bash
# ============================================================================
# czsc_mi Rust 一键安装脚本（发布包内自带，随 release 分发）
#
# 用法（在解压后的包目录内执行）：
#   sudo ./install.sh                       # 完整安装（二进制+web+systemd+nginx+环境变量模板）
#   sudo ./install.sh --prefix /opt/czsc-mi # 指定安装根
#   ./install.sh --dry-run                  # 只打印将执行的动作
#   ./install.sh --skip nginx,cron          # 跳过某些步骤
#   ./install.sh --uninstall                # 卸载服务与安装目录（保留数据）
#
# 兼容架构：x86_64 (amd64) / aarch64 (arm64)；脚本会校验包架构与主机一致。
# 安装内容：mystery-server 二进制 + Leptos WASM web + Python 归一层 + cron 脚本。
# 数据目录（DB/自选股/配置）一律不覆盖，仅首次创建模板。
# ============================================================================
set -euo pipefail

PREFIX="${PREFIX:-/opt/czsc-mi}"
DATA_DIR="${DATA_DIR:-/var/lib/czsc-mi}"
USER_NAME="${USER_NAME:-$(id -un)}"
PORT="${PORT:-18620}"
SQL_PORT="${SQL_PORT:-18610}"
SKIP="${SKIP:-${2:-}}"
DRY_RUN=0
UNINSTALL=0

for arg in "$@"; do
  case "$arg" in
    --prefix=*) PREFIX="${arg#--prefix=}" ;;
    --data-dir=*) DATA_DIR="${arg#--data-dir=}" ;;
    --user=*) USER_NAME="${arg#--user=}" ;;
    --port=*) PORT="${arg#--port=}" ;;
    --skip=*) SKIP="${arg#--skip=}" ;;
    --dry-run) DRY_RUN=1 ;;
    --uninstall) UNINSTALL=1 ;;
  esac
done

SUDO=""
[ "$(id -u)" != 0 ] && SUDO="sudo"
DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
VERSION="$(cat "$DIR/VERSION" 2>/dev/null || echo unknown)"
PKG_ARCH="$(cat "$DIR/ARCH" 2>/dev/null || echo unknown)"
SU_NAME=$(uname -m)
HOST_ARCH="unknown"
case "$SU_NAME" in
  x86_64|amd64) HOST_ARCH="amd64" ;;
  aarch64|arm64) HOST_ARCH="arm64" ;;
esac

log(){ echo "[$(date '+%F %T')] $*"; }
run(){ if [ "$DRY_RUN" = 1 ]; then echo "  [DRY] $*"; else "$@"; fi; }
skip(){ [ -n "$SKIP" ] && echo ",$SKIP," | grep -q ",$1,"; }

if [ "$UNINSTALL" = 1 ]; then
  log "卸载 czsc-mi（保留数据目录 $DATA_DIR）"
  run bash -c "$SUDO systemctl --user stop mystery-rust.service czsc-sql.service 2>/dev/null || true"
  run bash -c "$SUDO systemctl --user disable mystery-rust.service czsc-sql.service 2>/dev/null || true"
  run bash -c "rm -f \"\$HOME/.config/systemd/user/mystery-rust.service\" \"\$HOME/.config/systemd/user/czsc-sql.service\""
  run bash -c "$SUDO systemctl --user daemon-reload 2>/dev/null || true"
  log "✅ 已卸载服务；如需彻底删除：sudo rm -rf $PREFIX（数据 $DATA_DIR 未动）"
  exit 0
fi

log "czsc-mi 一键安装 ${VERSION} | 包架构=${PKG_ARCH} 主机架构=${HOST_ARCH} | 前缀=$PREFIX"
if [ "$PKG_ARCH" != "unknown" ] && [ "$PKG_ARCH" != "$HOST_ARCH" ]; then
  echo "❌ 架构不匹配：本包为 $PKG_ARCH，主机为 $HOST_ARCH。请下载对应架构的 release。" >&2
  exit 1
fi

# ---------- 0. 目录 ----------
log "0/6 创建目录"
run bash -c "$SUDO mkdir -p '$PREFIX/bin' '$PREFIX/web' '$PREFIX/python' '$PREFIX/scripts' '$DATA_DIR/config' '$DATA_DIR/logs' '$DATA_DIR/db'"

# ---------- 1. 二进制 + web ----------
if ! skip bin; then
  log "1/6 安装 mystery-server 二进制 + WASM web"
  run bash -c "$SUDO install -m 0755 '$DIR/bin/mystery-server' '$PREFIX/bin/mystery-server'"
  run bash -c "$SUDO cp -r '$DIR/web/.' '$PREFIX/web/'"
  run bash -c "$SUDO chmod -R a+rX '$PREFIX/web'"
fi

# ---------- 2. Python 归一层 ----------
if ! skip python; then
  log "2/6 安装 Python 归一编码层（canonical.py / codes.py 等 adapters）"
  run bash -c "$SUDO cp -r '$DIR/python/.' '$PREFIX/python/'"
  run bash -c "$SUDO chmod -R a+rX '$PREFIX/python'"
fi

# ---------- 3. 环境变量模板 ----------
if ! skip config; then
  log "3/6 写入环境变量模板（仅首次，不覆盖已有）"
  if [ ! -f "$DATA_DIR/config/runtime.env" ]; then
    run bash -c "cat > '$DATA_DIR/config/runtime.env' <<EOF
export MYSTERY_RUST_PORT=$PORT
export MYSTERY_WEB_DIR=$PREFIX/web
export MYSTERY_SQL_ENABLED=1
export MYSTERY_SQL_URL=http://127.0.0.1:$SQL_PORT/sql
export MYSTERY_WRITE_ENABLED=0
export MYSTERY_DB_PATH=$DATA_DIR/db/mystery_cache.db
export MYSTERY_LOG_DIR=$DATA_DIR/logs
export MYSTERY_NAME_CACHE=$DATA_DIR/config/name_cache.json
export MYSTERY_AUTH_DIR=$DATA_DIR/config
EOF"
  else
    log "   runtime.env 已存在，跳过（保护本地配置）"
  fi
  run bash -c "$SUDO chown -R '$USER_NAME' '$DATA_DIR' 2>/dev/null || true"
fi

# ---------- 4. systemd 服务 ----------
if ! skip systemd; then
  log "4/6 安装 systemd user 服务（mystery-rust）"
  UNIT_DIR="$HOME/.config/systemd/user"
  run bash -c "mkdir -p '$UNIT_DIR'"
  if [ -f "$DIR/deploy/systemd/mystery-rust.service" ]; then
    run bash -c "sed -e 's|@PREFIX@|$PREFIX|g' -e 's|@DATA_DIR@|$DATA_DIR|g' -e 's|@PORT@|$PORT|g' '$DIR/deploy/systemd/mystery-rust.service' > '$UNIT_DIR/mystery-rust.service'"
  fi
  run bash -c "systemctl --user daemon-reload 2>/dev/null || true"
  run bash -c "systemctl --user enable mystery-rust.service 2>/dev/null || true"
  log "   提示：先确保 SQL 网关(:$SQL_PORT) 可用，再 systemctl --user start mystery-rust"
fi

# ---------- 5. nginx 反代模板 ----------
if ! skip nginx; then
  log "5/6 安装 nginx 反代模板（需按域名手动启用）"
  if [ -f "$DIR/deploy/nginx/czsc-mi.conf.template" ]; then
    run bash -c "$SUDO cp '$DIR/deploy/nginx/czsc-mi.conf.template' /etc/nginx/sites-available/czsc-mi.conf 2>/dev/null || true"
    log "   模板已放 /etc/nginx/sites-available/czsc-mi.conf，请把 server_name 改成你的域名后 ln -s 启用"
  fi
fi

# ---------- 6. cron 脚本 ----------
if ! skip cron; then
  log "6/6 安装定时同步脚本（归一层编码，供其它数据源 adapter 复用）"
  run bash -c "$SUDO cp -r '$DIR/scripts/.' '$PREFIX/scripts/' 2>/dev/null || true"
fi

log "✅ 安装完成。启动：systemctl --user start mystery-rust；健康检查：curl -s http://127.0.0.1:$PORT/health"
log "   版本=$VERSION  架构=$HOST_ARCH  数据目录=$DATA_DIR"

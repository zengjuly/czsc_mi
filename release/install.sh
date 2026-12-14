#!/usr/bin/env bash
# ============================================================================
# czsc_mi Rust 一键安装脚本（发布包内自带，随 release 分发）
#
# 用法（在解压后的包目录内执行）：
#   sudo ./install.sh                          # 完整安装（二进制+web+systemd+nginx+环境变量模板）
#   ./install.sh --prefix /opt/czsc-mi         # 指定安装根（空格与 = 两种形式均支持）
#   ./install.sh --data-dir /var/lib/czsc-mi   # 指定数据目录
#   ./install.sh --dry-run                     # 只打印将执行的动作
#   ./install.sh --skip nginx,cron             # 跳过某些步骤（空格与 = 两种形式均支持）
#   ./install.sh --uninstall                   # 只卸载本包安装的 mystery-rust 服务（保留数据与其它服务）
#   ./install.sh --help                        # 显示帮助
#
# 兼容架构：x86_64 (amd64) / aarch64 (arm64)；脚本会校验包架构与主机一致。
# 安装内容：mystery-server 二进制 + Leptos WASM web + Python 归一层 + cron 脚本。
# 数据目录（DB/自选股/配置）一律不覆盖，仅首次创建模板。
#
# 修复记录（2026-12-14）：
#   1) runtime.env 去掉 export 前缀 —— systemd EnvironmentFile 不接受 export，
#      旧版生成的变量被 systemd 全部忽略，导致业务配置（SQL token/写开关等）失效。
#   2) 写 runtime.env 时用 sudo tee（与步骤0的 sudo mkdir 权限一致），
#      修复非 root + 需 sudo 建目录时安装中断于半安装状态的问题。
#   3) 参数解析改为 while/case 支持空格形式（--prefix X / --skip a,b），
#      移除脆弱的 "${2:-}" 位置参数回退。
#   4) --uninstall 不再用 sudo 执行 systemctl --user（会切到 root session），
#      且只操作本包的 mystery-rust.service，不误删独立的 czsc-sql.service。
#   5) 补齐 cfg_meta.json 兼容路径：若二进制硬编码路径缺文件，从包内 deploy 复制。
# ============================================================================
set -euo pipefail

PREFIX="${PREFIX:-/opt/czsc-mi}"
DATA_DIR="${DATA_DIR:-/var/lib/czsc-mi}"
USER_NAME="${USER_NAME:-$(id -un)}"
PORT="${PORT:-18620}"
SQL_PORT="${SQL_PORT:-18610}"
SKIP="${SKIP:-}"
DRY_RUN=0
UNINSTALL=0

usage(){
  sed -n '2,22p' "${BASH_SOURCE[0]}" | sed 's/^# \{0,1\}//'
}

while [ $# -gt 0 ]; do
  case "$1" in
    --prefix=*)   PREFIX="${1#--prefix=}" ;;
    --prefix)     PREFIX="${2:-}"; shift ;;
    --data-dir=*) DATA_DIR="${1#--data-dir=}" ;;
    --data-dir)   DATA_DIR="${2:-}"; shift ;;
    --user=*)     USER_NAME="${1#--user=}" ;;
    --user)       USER_NAME="${2:-}"; shift ;;
    --port=*)     PORT="${1#--port=}" ;;
    --port)       PORT="${2:-}"; shift ;;
    --skip=*)     SKIP="${1#--skip=}" ;;
    --skip)       SKIP="${2:-}"; shift ;;
    --dry-run)    DRY_RUN=1 ;;
    --uninstall)  UNINSTALL=1 ;;
    --help|-h)    usage; exit 0 ;;
    *) echo "⚠️  未知参数：$1（用 --help 查看用法）" >&2 ;;
  esac
  shift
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
  log "卸载 czsc-mi（仅本包 mystery-rust 服务；数据目录 $DATA_DIR 与其它服务保留）"
  # 注意：systemctl --user 必须用当前用户会话执行，不能加 sudo（会切到 root session）。
  run bash -c "systemctl --user stop mystery-rust.service 2>/dev/null || true"
  run bash -c "systemctl --user disable mystery-rust.service 2>/dev/null || true"
  run bash -c "rm -f \"\$HOME/.config/systemd/user/mystery-rust.service\""
  run bash -c "systemctl --user daemon-reload 2>/dev/null || true"
  log "✅ 已卸载 mystery-rust 服务；如需彻底删除文件：sudo rm -rf $PREFIX（数据 $DATA_DIR 未动）"
  exit 0
fi

log "czsc-mi 一键安装 ${VERSION} | 包架构=${PKG_ARCH} 主机架构=${HOST_ARCH} | 前缀=$PREFIX 数据=$DATA_DIR"
if [ "$PKG_ARCH" != "unknown" ] && [ "$PKG_ARCH" != "$HOST_ARCH" ]; then
  echo "❌ 架构不匹配：本包为 $PKG_ARCH，主机为 $HOST_ARCH。请下载对应架构的 release。" >&2
  exit 1
fi

# ---------- 0. 目录 ----------
log "0/7 创建目录"
run bash -c "$SUDO mkdir -p '$PREFIX/bin' '$PREFIX/web' '$PREFIX/python' '$PREFIX/scripts' '$DATA_DIR/config' '$DATA_DIR/logs' '$DATA_DIR/db'"
# 确保数据目录归属运行用户（后续 config 写入依赖此权限）
run bash -c "$SUDO chown -R '$USER_NAME' '$DATA_DIR/config' '$DATA_DIR/logs' 2>/dev/null || true"

# ---------- 1. 二进制 + web ----------
if ! skip bin; then
  log "1/7 安装 mystery-server 二进制 + WASM web"
  run bash -c "$SUDO install -m 0755 '$DIR/bin/mystery-server' '$PREFIX/bin/mystery-server'"
  run bash -c "$SUDO cp -r '$DIR/web/.' '$PREFIX/web/'"
  run bash -c "$SUDO chmod -R a+rX '$PREFIX/web'"
fi

# ---------- 2. Python 归一层 ----------
if ! skip python; then
  log "2/7 安装 Python 归一编码层（canonical.py / codes.py 等 adapters）"
  run bash -c "$SUDO cp -r '$DIR/python/.' '$PREFIX/python/'"
  run bash -c "$SUDO chmod -R a+rX '$PREFIX/python'"
fi

# ---------- 3. 环境变量模板 ----------
if ! skip config; then
  log "3/7 写入环境变量模板（systemd 兼容格式；仅首次，不覆盖已有）"
  if [ ! -f "$DATA_DIR/config/runtime.env" ]; then
    # systemd EnvironmentFile 只接受 KEY=VALUE，不接受 export 前缀。
    if [ "$DRY_RUN" = 1 ]; then
      echo "  [DRY] write $DATA_DIR/config/runtime.env (KEY=VALUE format)"
    else
      $SUDO tee "$DATA_DIR/config/runtime.env" >/dev/null <<EOF
# systemd EnvironmentFile: KEY=VALUE only, no 'export' prefix
MYSTERY_RUST_PORT=$PORT
MYSTERY_WEB_DIR=$PREFIX/web
MYSTERY_SQL_ENABLED=1
MYSTERY_SQL_URL=http://127.0.0.1:$SQL_PORT/sql
MYSTERY_WRITE_ENABLED=0
MYSTERY_DB_PATH=$DATA_DIR/db/mystery_cache.db
MYSTERY_LOG_DIR=$DATA_DIR/logs
MYSTERY_NAME_CACHE=$DATA_DIR/config/name_cache.json
MYSTERY_AUTH_DIR=$DATA_DIR/config
EOF
    fi
  else
    log "   runtime.env 已存在，跳过（保护本地配置）"
  fi
  run bash -c "$SUDO chown -R '$USER_NAME' '$DATA_DIR' 2>/dev/null || true"
fi

# ---------- 4. systemd 服务 ----------
if ! skip systemd; then
  log "4/7 安装 systemd user 服务（mystery-rust）"
  UNIT_DIR="$HOME/.config/systemd/user"
  run bash -c "mkdir -p '$UNIT_DIR'"
  if [ -f "$DIR/deploy/systemd/mystery-rust.service" ]; then
    run bash -c "sed -e 's|@PREFIX@|$PREFIX|g' -e 's|@DATA_DIR@|$DATA_DIR|g' -e 's|@PORT@|$PORT|g' '$DIR/deploy/systemd/mystery-rust.service' > '$UNIT_DIR/mystery-rust.service'"
  fi
  run bash -c "systemctl --user daemon-reload 2>/dev/null || true"
  run bash -c "systemctl --user enable mystery-rust.service 2>/dev/null || true"
  log "   提示：先确保 SQL 网关(:$SQL_PORT) 可用，再 systemctl --user start mystery-rust"
fi

# ---------- 5. cfg_meta.json 兼容路径 ----------
if ! skip cfgmeta; then
  log "5/7 安装 cfg_meta.json 到二进制硬编码路径（若缺失）"
  # 注意：mystery-server 二进制内硬编码读取 /home/ubuntu/czsc_rust_dev/...，
  # 与运行用户无关，因此目标路径固定为 /home/ubuntu（非 $USER_NAME）。
  CFG_DST="/home/ubuntu/czsc_rust_dev/rust/crates/mystery-server/cfg_meta.json"
  CFG_SRC=""
  for c in "$DIR/deploy/cfg_meta.json" "$DIR/cfg_meta.json"; do
    [ -f "$c" ] && CFG_SRC="$c" && break
  done
  if [ -n "$CFG_SRC" ] && [ ! -f "$CFG_DST" ]; then
    run bash -c "mkdir -p \"\$(dirname '$CFG_DST')\" && cp '$CFG_SRC' '$CFG_DST'"
  elif [ -f "$CFG_DST" ]; then
    log "   cfg_meta.json 已存在，跳过"
  else
    log "   包内未附带 cfg_meta.json，跳过（若 /api/config/overview 报 500 请手动提供）"
  fi
fi

# ---------- 6. nginx 反代模板 ----------
if ! skip nginx; then
  log "6/7 安装 nginx 反代模板（需按域名手动启用）"
  if [ -f "$DIR/deploy/nginx/czsc-mi.conf.template" ]; then
    run bash -c "$SUDO cp '$DIR/deploy/nginx/czsc-mi.conf.template' /etc/nginx/sites-available/czsc-mi.conf 2>/dev/null || true"
    log "   模板已放 /etc/nginx/sites-available/czsc-mi.conf，请把 server_name 改成你的域名后 ln -s 启用"
  fi
fi

# ---------- 7. cron 脚本 ----------
if ! skip cron; then
  log "7/7 安装定时同步脚本（归一层编码，供其它数据源 adapter 复用）"
  run bash -c "$SUDO cp -r '$DIR/scripts/.' '$PREFIX/scripts/' 2>/dev/null || true"
fi

log "✅ 安装完成。启动：systemctl --user start mystery-rust；健康检查：curl -s http://127.0.0.1:$PORT/health"
log "   版本=$VERSION  架构=$HOST_ARCH  数据目录=$DATA_DIR"

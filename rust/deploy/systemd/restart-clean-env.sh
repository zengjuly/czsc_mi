#!/bin/bash
# W230：干净重启 Rust 服务。
# 关键：不再 export MYSTERY_CANDLE_ENABLED / MYSTERY_CHAN_ENABLED / MYSTERY_CHAN_SCORE，
# 让这三个开关走 override 文件（网页可配）+ config.yaml 默认。
set -e
cd /home/ubuntu/czsc_rust_dev/rust

# 停旧进程（当前 PID 257798，nohup 起的 session scope）
OLDPID=$(pgrep -f "target/release/mystery-server" | head -1)
echo "旧进程 PID=$OLDPID"
if [ -n "$OLDPID" ]; then
  kill "$OLDPID" 2>/dev/null || true
  for i in $(seq 1 20); do
    kill -0 "$OLDPID" 2>/dev/null || break
    sleep 0.5
  done
  if kill -0 "$OLDPID" 2>/dev/null; then
    echo "旧进程未退，SIGKILL"
    kill -9 "$OLDPID" 2>/dev/null || true
  fi
fi

# 新 env：完整复刻原 env，唯独不设三个开关
export HOME=/home/ubuntu
export PATH=/home/ubuntu/.cargo/bin:/usr/local/sbin:/usr/local/bin:/usr/sbin:/usr/bin:/sbin:/bin
export XDG_RUNTIME_DIR=/run/user/1001
export MYSTERY_RUST_PORT=18620
export MYSTERY_WEB_DIR=/home/ubuntu/czsc_rust_dev/rust/crates/mystery-web/dist
export MYSTERY_SQL_ENABLED=1
export MYSTERY_SQL_URL=http://127.0.0.1:18610/sql
export MYSTERY_WRITE_ENABLED=1
export MYSTERY_CLI_PATH=/home/ubuntu/stock/venv/bin/czsc-mi
export MYSTERY_VENV_PYTHON=/home/ubuntu/stock/venv/bin/python
export MYSTERY_DB_PATH=/home/ubuntu/stock/data/db/mystery_cache.db
export MYSTERY_REPO_DIR=/home/ubuntu/stock/czsc_mi
export MYSTERY_CONFIG_SCRIPT=/home/ubuntu/czsc_rust_dev/rust/scripts/config_panel.py
export MYSTERY_WATCHLIST_SCRIPT=/home/ubuntu/czsc_rust_dev/rust/scripts/watchlist_panel.py
export MYSTERY_WATCHLIST=/home/ubuntu/stock/czsc_mi/data/watchlist.json
export MYSTERY_LOG_DIR=/home/ubuntu/.local/state/czsc-mi

nohup ./target/release/mystery-server > /home/ubuntu/czsc_rust_dev/rust/mystery-server.log 2>&1 &
NEWPID=$!
echo "新进程 PID=$NEWPID"
sleep 3
echo "=== 健康检查 ==="
curl -s http://127.0.0.1:18620/api/health | head -c 400
echo
echo "=== 开关env确认(应为空) ==="
sudo tr '\0' '\n' < /proc/$NEWPID/environ 2>/dev/null | grep -E "MYSTERY_(CANDLE|CHAN)" || echo "三个开关env已全部移除 ✓"

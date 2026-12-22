#!/usr/bin/env python3
# -*- coding: utf-8 -*-
"""O2 端 SQL-over-HTTP 服务（czsc_mi 前后端分离 / 方案 C）。

在 O2 真实 SQLite 主库上执行 O1 瘦前端转发来的 SQL，以 JSON 返回结果集。
纯标准库实现（无第三方依赖），绑定 127.0.0.1，由 nginx /sql/ 反代对外暴露，
用 X-SQL-Token 做鉴权，nginx 层再叠加来源 IP 白名单。

支持的 op:
  execute       - cur.execute(sql, params) → 返回 columns/rows/rowcount/lastrowid
  executemany   - cur.executemany(sql, params_list)
  executescript - cur.executescript(sql)（schema DDL/迁移用）

启动:
  MYSTERY_DB_PATH=/home/ubuntu/stock/data/db/mystery_cache.db \
  MYSTERY_SQL_TOKEN=<random> MYSTERY_SQL_PORT=18610 \
    /home/ubuntu/stock/venv/bin/python sql_server.py
"""
from __future__ import annotations

import gzip
import json
import os
import sqlite3
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer

DB_PATH = os.environ.get(
    "MYSTERY_DB_PATH", "/home/ubuntu/stock/data/db/mystery_cache.db")
TOKEN = os.environ.get("MYSTERY_SQL_TOKEN", "")
PORT = int(os.environ.get("MYSTERY_SQL_PORT", "18610"))
MAX_ROWS = int(os.environ.get("MYSTERY_SQL_MAX_ROWS", "200000"))
BINDFILE = os.environ.get("MYSTERY_SQL_BIND", "127.0.0.1")


def _json_default(o):
    if isinstance(o, (bytes, bytearray)):
        return o.decode("utf-8", "replace")
    return str(o)


class Handler(BaseHTTPRequestHandler):
    protocol_version = "HTTP/1.1"

    def _send(self, obj, code=200):
        data = json.dumps(obj, ensure_ascii=False,
                          default=_json_default).encode("utf-8")
        # W128: 客户端声明 gzip 且结果较大时压缩，显著加快大结果集经 shim 传输
        accept = self.headers.get("Accept-Encoding", "")
        if "gzip" in accept and len(data) >= 2048:
            data = gzip.compress(data, compresslevel=1)
            zipped = True
        else:
            zipped = False
        self.send_response(code)
        self.send_header("Content-Type", "application/json; charset=utf-8")
        if zipped:
            self.send_header("Content-Encoding", "gzip")
        self.send_header("Content-Length", str(len(data)))
        self.end_headers()
        self.wfile.write(data)

    def _authorized(self) -> bool:
        if not TOKEN:  # 未设 token 时不鉴权（仅本地/内层 nginx 保护场景）
            return True
        return self.headers.get("X-SQL-Token", "") == TOKEN

    def do_GET(self):
        if self.path.split("?")[0].rstrip("/") in ("/health", "/sql/health"):
            self._send({"ok": True, "db": os.path.basename(DB_PATH),
                        "token_required": bool(TOKEN)})
        else:
            self._send({"ok": False, "error": "not found"}, 404)

    def do_POST(self):
        if not self._authorized():
            self._send({"ok": False, "error": "unauthorized"}, 401)
            return
        path = self.path.split("?")[0].rstrip("/")
        if path not in ("/sql", "/sql/"):
            self._send({"ok": False, "error": "not found"}, 404)
            return
        try:
            length = int(self.headers.get("Content-Length", "0"))
            body = json.loads(self.rfile.read(length).decode("utf-8"))
            op = body.get("op", "execute")
            sql = body.get("sql", "")
            params = body.get("params") or []

            conn = sqlite3.connect(DB_PATH, timeout=30, check_same_thread=False)
            try:
                cur = conn.cursor()
                if op == "executescript":
                    cur.executescript(sql)
                    conn.commit()
                    self._send({"ok": True})
                    return
                if op == "executemany":
                    cur.executemany(sql, [tuple(p) for p in params])
                    conn.commit()
                    self._send({"ok": True, "rowcount": cur.rowcount})
                    return
                if op == "execute":
                    cur.execute(sql, tuple(params))
                    cols = ([d[0] for d in cur.description]
                            if cur.description else [])
                    rows = cur.fetchmany(MAX_ROWS) if cols else []
                    conn.commit()
                    self._send({
                        "ok": True, "columns": cols, "rows": rows,
                        "rowcount": cur.rowcount, "lastrowid": cur.lastrowid,
                    })
                    return
                self._send({"ok": False, "error": f"unknown op: {op}"}, 400)
            finally:
                conn.close()
        except Exception as e:  # noqa: BLE001
            self._send({"ok": False,
                        "error": f"{type(e).__name__}: {str(e)[:500]}"}, 400)

    def log_message(self, fmt, *args):
        # 静默访问日志（避免高频 SQL 刷屏），仅异常由 _send 返回体体现
        return


def main():
    srv = ThreadingHTTPServer((BINDFILE, PORT), Handler)
    print(f"[sql_server] listening on {BINDFILE}:{PORT} db={DB_PATH} "
          f"token={'on' if TOKEN else 'off'}", flush=True)
    try:
        srv.serve_forever()
    except KeyboardInterrupt:
        pass
    finally:
        srv.server_close()


if __name__ == "__main__":
    main()

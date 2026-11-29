#!/usr/bin/env python3
"""W222 个股评论 CRUD 桥接（复用原版 MysteryDB，口径零偏差）。

子命令：
  list <symbol>                         只读：列出该股评论
  add <symbol> <content_b64> <bk>       写：新增评论
  update <id> <content_b64> <bk>        写：修改评论
  delete <id> <bk>                      写：删除评论
  snapshot <out_json>                   只读：stock_comment 表快照（零残留校验）
  restore <snapshot_json>               写：从快照恢复（测试回滚，非 API）

设计要点：写前把 stock_comment 表备份为表级 JSON（生产库 2.9G，不做整库备份），
所有业务写入复用原版 MysteryDB.add_comment/list_comments/update_comment/delete_comment。
"""
from __future__ import annotations

import base64
import json
import os
import sqlite3
import sys
from datetime import datetime
from pathlib import Path

from mystery.store.db import MysteryDB

TABLE = "stock_comment"


def _db() -> MysteryDB:
    return MysteryDB()


def _db_path() -> str:
    return os.environ.get("MYSTERY_DB_PATH") or _db().db_path


def _decode(s: str) -> str:
    return base64.b64decode(s).decode("utf-8")


def _snapshot(db_path: str) -> dict:
    conn = sqlite3.connect(db_path, timeout=30)
    try:
        cur = conn.execute("SELECT * FROM stock_comment")
        cols = [d[0] for d in cur.description]
        rows = [dict(zip(cols, r)) for r in cur.fetchall()]
        return {"cols": cols, "rows": rows}
    finally:
        conn.close()


def _backup(db_path: str, backup_dir: str, reason: str) -> str:
    Path(backup_dir).mkdir(parents=True, exist_ok=True)
    doc = {TABLE: _snapshot(db_path)}
    doc["_meta"] = {"reason": reason, "at": datetime.now().isoformat(), "db": db_path}
    fn = Path(backup_dir) / f"cmt_{datetime.now().strftime('%Y%m%d_%H%M%S_%f')}.json"
    fn.write_text(json.dumps(doc, ensure_ascii=False), encoding="utf-8")
    return str(fn)


def _restore(db_path: str, doc: dict) -> None:
    snap = doc.get("data", doc)
    meta = snap.get(TABLE)
    if not meta:
        return
    conn = sqlite3.connect(db_path, timeout=30)
    try:
        conn.execute("DELETE FROM stock_comment")
        cols = meta["cols"]
        ph = ",".join("?" for _ in cols)
        colstr = ",".join(cols)
        rows = [tuple(r.get(c) for c in cols) for r in meta["rows"]]
        if rows:
            conn.executemany(f"INSERT INTO stock_comment ({colstr}) VALUES ({ph})", rows)
        conn.commit()
    finally:
        conn.close()


def main() -> None:
    if len(sys.argv) < 2:
        print(json.dumps({"ok": False, "error": "missing subcommand"}, ensure_ascii=False))
        return
    cmd = sys.argv[1]
    db_path = _db_path()

    if cmd == "list":
        rows = _db().list_comments(sys.argv[2])
        print(json.dumps({"ok": True, "data": rows, "count": len(rows)}, ensure_ascii=False))
        return

    if cmd == "snapshot":
        print(json.dumps({"ok": True, "data": {TABLE: _snapshot(db_path)}}, ensure_ascii=False))
        return

    if cmd == "restore":
        doc = json.loads(Path(sys.argv[2]).read_text(encoding="utf-8"))
        _restore(db_path, doc)
        print(json.dumps({"ok": True, "data": "restored"}, ensure_ascii=False))
        return

    if cmd == "add":
        symbol, content, bk = sys.argv[2], _decode(sys.argv[3]), sys.argv[4]
        backup = _backup(db_path, bk, "comment_added")
        cid = _db().add_comment(symbol, content)
        print(json.dumps({"ok": True, "data": {"id": int(cid)}, "backup": backup}, ensure_ascii=False))
        return

    if cmd == "update":
        cid, content, bk = int(sys.argv[2]), _decode(sys.argv[3]), sys.argv[4]
        backup = _backup(db_path, bk, "comment_updated")
        ok = _db().update_comment(cid, content)
        print(json.dumps({"ok": True, "data": {"id": cid, "updated": bool(ok)}, "backup": backup}, ensure_ascii=False))
        return

    if cmd == "delete":
        cid, bk = int(sys.argv[2]), sys.argv[3]
        backup = _backup(db_path, bk, "comment_deleted")
        ok = _db().delete_comment(cid)
        print(json.dumps({"ok": True, "data": {"id": cid, "deleted": bool(ok)}, "backup": backup}, ensure_ascii=False))
        return

    print(json.dumps({"ok": False, "error": f"unknown cmd: {cmd}"}, ensure_ascii=False))


if __name__ == "__main__":
    main()

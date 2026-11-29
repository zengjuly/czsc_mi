#!/usr/bin/env python3
"""W220 观测条件规则 CRUD 桥接（复用原版 MysteryDB，口径零偏差）。

子命令：
  list                          只读：列出全部规则（含条件/标的）
  detail <rule_id>              只读：单规则完整结构
  add <payload_b64> <backup_dir>          写：新增规则
  update <rule_id> <payload_b64> <backup_dir>  写：更新规则
  delete <rule_id> <backup_dir>           写：删除规则
  snapshot <out_json>           只读：三表数据快照（用于零残留校验）
  restore <backup_json>         写：从快照恢复三表（测试回滚用，非 API 暴露）

设计要点（对齐 W218/W219）：
- 所有写操作先备份 watch_rule/watch_condition/watch_rule_target 三表为 JSON。
- 规则增删改后调用原版 watch_sync.sync_after_change（W161 mi_fav 推送，异常隔离）。
- payload 用 base64 传 JSON，避免 shell/参数注入。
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

TABLES = ["watch_rule", "watch_condition", "watch_rule_target"]


def _db() -> MysteryDB:
    return MysteryDB()


def _db_path() -> str:
    return os.environ.get("MYSTERY_DB_PATH") or _db().db_path


def _decode_b64(s: str) -> dict:
    return json.loads(base64.b64decode(s).decode("utf-8"))


def _snapshot_tables(db_path: str) -> dict:
    out = {}
    conn = sqlite3.connect(db_path, timeout=30)
    try:
        for t in TABLES:
            cur = conn.execute(f"SELECT * FROM {t}")
            cols = [d[0] for d in cur.description]
            out[t] = {"cols": cols, "rows": [dict(zip(cols, r)) for r in cur.fetchall()]}
    finally:
        conn.close()
    return out


def _write_backup(db_path: str, backup_dir: str, reason: str) -> str:
    Path(backup_dir).mkdir(parents=True, exist_ok=True)
    snap = _snapshot_tables(db_path)
    snap["_meta"] = {"reason": reason, "at": datetime.now().isoformat(), "db": db_path}
    fn = Path(backup_dir) / f"wr_{datetime.now().strftime('%Y%m%d_%H%M%S_%f')}.json"
    fn.write_text(json.dumps(snap, ensure_ascii=False), encoding="utf-8")
    return str(fn)


def _restore_tables(db_path: str, snap: dict) -> None:
    conn = sqlite3.connect(db_path, timeout=30)
    try:
        for t in reversed(TABLES):
            meta = snap.get(t)
            if not meta:
                continue
            conn.execute(f"DELETE FROM {t}")
            cols = meta["cols"]
            ph = ",".join("?" for _ in cols)
            colstr = ",".join(cols)
            rows = [tuple(r.get(c) for c in cols) for r in meta["rows"]]
            if rows:
                conn.executemany(f"INSERT INTO {t} ({colstr}) VALUES ({ph})", rows)
        conn.commit()
    finally:
        conn.close()


def _sync(reason: str) -> None:
    try:
        from mystery.services import watch_sync
        watch_sync.sync_after_change(_db(), reason=reason)
    except Exception:
        pass


def _rule_full(rid: int) -> dict:
    db = _db()
    rules = db.list_rules()
    r = next((x for x in rules if int(x.get("id", 0)) == rid), None)
    return r or {}


def _annotate_dynamic(rules: list) -> list:
    """W226：为每条规则标注动态作用域解析结果，供前端折叠展示。

    不修改 targets 原始结构（口径零偏差，list/detail 仍返回原版 list_rules 结构），
    只在规则顶层附加 ``dynamic_scopes``：
      [{"kind": "all"|"board", "label": "全部自选股"/"子目录名",
        "resolved": N, "symbols": [...]（前 20 只，仅计数展示用）}]
    前端据此显示「全部自选股（动态 253 只）」而不逐条罗列。
    """
    from mystery.services import watch_service as WS
    for r in rules:
        # 兼容 SQL items 契约（前端列表用 n_cond/n_target 聚合字段）
        r["n_cond"] = len(r.get("conditions") or [])
        r["n_target"] = len(r.get("targets") or [])
        scopes = []
        for t in (r.get("targets") or []):
            sym = str(t.get("symbol") or "")
            sec = str(t.get("sec_type") or "stock")
            if sec == "all" or sym == WS.DYN_ALL_SYMBOL:
                syms = [it["symbol"] for it in WS._watch_items() if it.get("symbol")]
                scopes.append({"kind": "all", "label": "全部自选股",
                               "resolved": len(syms), "symbols": syms[:20]})
            elif sec == "board" or sym.startswith(WS.DYN_BOARD_SYMBOL):
                bn = str(t.get("name") or "")
                syms = WS._board_symbols(bn)
                scopes.append({"kind": "board", "label": bn,
                               "resolved": len(syms), "symbols": syms[:20]})
        r["dynamic_scopes"] = scopes
    return rules


def main() -> None:
    if len(sys.argv) < 2:
        print(json.dumps({"ok": False, "error": "missing subcommand"}, ensure_ascii=False))
        return
    cmd = sys.argv[1]
    db_path = _db_path()

    if cmd == "list":
        rules = _annotate_dynamic(_db().list_rules())
        print(json.dumps({"ok": True, "data": rules, "count": len(rules)}, ensure_ascii=False))
        return

    if cmd == "detail":
        rid = int(sys.argv[2])
        print(json.dumps({"ok": True, "data": _annotate_dynamic([_rule_full(rid)])[0]}, ensure_ascii=False))
        return

    if cmd == "resolve":
        # W226：只读解析动态作用域（不写库、不触发通知），给前端表单实时预览「将覆盖 N 只」。
        from mystery.services import watch_service as WS
        kind = sys.argv[2] if len(sys.argv) > 2 else "all"
        if kind == "all":
            syms = [it["symbol"] for it in WS._watch_items() if it.get("symbol")]
            print(json.dumps({"ok": True, "data": {"kind": "all", "count": len(syms),
                                                   "symbols": syms[:20]}}, ensure_ascii=False))
        elif kind == "boards":
            from mystery.services import watchlist as WL
            # W226：tdx 快照目录 + watchlist 条目 board 字段里的目录（快照缺失时的真实来源）
            names = list(WL.list_tdx_boards())
            snap = WL.load_tdx_boards() or {}
            for it in WL.load_watchlist_items():
                for b in (it.get("board") or []):
                    if b and b not in names:
                        names.append(b)
            out = [{"name": b, "count": len(WS._board_symbols(b))} for b in names]
            print(json.dumps({"ok": True, "data": {"kind": "boards", "boards": out}}, ensure_ascii=False))
        else:
            bn = sys.argv[3] if len(sys.argv) > 3 else ""
            syms = WS._board_symbols(bn)
            print(json.dumps({"ok": True, "data": {"kind": "board", "name": bn,
                                                   "count": len(syms), "symbols": syms[:20]}}, ensure_ascii=False))
        return

    if cmd == "snapshot":
        snap = _snapshot_tables(db_path)
        print(json.dumps({"ok": True, "data": snap}, ensure_ascii=False))
        return

    if cmd == "restore":
        doc = json.loads(Path(sys.argv[2]).read_text(encoding="utf-8"))
        snap = doc.get("data", doc)  # snapshot 包了 {"ok","data"}；兼容裸快照
        _restore_tables(db_path, snap)
        print(json.dumps({"ok": True, "data": "restored"}, ensure_ascii=False))
        return

    if cmd == "add":
        payload = _decode_b64(sys.argv[2])
        bk = _write_backup(db_path, sys.argv[3], "watch_rule_added")
        db = _db()
        rid = db.add_rule(
            symbol=payload.get("symbol", ""),
            name=payload.get("name", ""),
            logic=payload.get("logic", "AND"),
            reason=payload.get("reason", ""),
            enabled=bool(payload.get("enabled", True)),
            notify=bool(payload.get("notify", True)),
            conditions=payload.get("conditions") or [],
            targets=payload.get("targets"),
        )
        _sync("watch_rule_added")
        print(json.dumps({"ok": True, "data": {"id": int(rid)}, "backup": bk}, ensure_ascii=False))
        return

    if cmd == "update":
        rid = int(sys.argv[2])
        payload = _decode_b64(sys.argv[3])
        bk = _write_backup(db_path, sys.argv[4], "watch_rule_updated")
        db = _db()
        ok = db.update_rule(rid, **payload)
        _sync("watch_rule_updated")
        print(json.dumps({"ok": True, "data": {"id": rid, "updated": bool(ok)}, "backup": bk}, ensure_ascii=False))
        return

    if cmd == "delete":
        rid = int(sys.argv[2])
        bk = _write_backup(db_path, sys.argv[3], "watch_rule_deleted")
        db = _db()
        ok = db.delete_rule(rid)
        _sync("watch_rule_deleted")
        print(json.dumps({"ok": True, "data": {"id": rid, "deleted": bool(ok)}, "backup": bk}, ensure_ascii=False))
        return

    if cmd == "check":
        # 手动检测（对齐原版 watch_view「运行观测检测」）：evaluate_all(db, notify=...)
        # notify 由参数控制（测试可关，避免打扰飞书群）。会写 last_hit_date/hit_count。
        notify = sys.argv[2] == "1" if len(sys.argv) > 2 else True
        bk = _write_backup(db_path, sys.argv[3] if len(sys.argv) > 3 else "/tmp", "watch_check")
        from mystery.services import watch_service
        res = watch_service.evaluate_all(_db(), notify=notify)
        rows = res.get("rows") or []
        # 只回传摘要，避免大表
        summary = [{
            "symbol": r.get("symbol"), "name": r.get("name"), "logic": r.get("logic"),
            "status": r.get("status"), "条件": r.get("条件"), "观测理由": r.get("观测理由"),
        } for r in rows[:200]]
        print(json.dumps({
            "ok": True,
            "data": {"n_rules": len(rows), "notified": int(res.get("notified") or 0), "rows": summary},
            "backup": bk,
        }, ensure_ascii=False))
        return

    print(json.dumps({"ok": False, "error": f"unknown cmd: {cmd}"}, ensure_ascii=False))


if __name__ == "__main__":
    main()

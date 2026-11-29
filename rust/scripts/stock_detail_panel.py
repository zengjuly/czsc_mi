#!/usr/bin/env python3
"""W225 个股完整明细增强桥接：复用原版纯函数现算吸筹研判，挂到 payload。

不重写任何业务口径：accumulation 由原版 mystery.core.accumulation.accumulation_from_result
（= result_fields.accumulation_of 的历史回退路径）现算，字段口径与原版个股页、日报完全一致。

用法：
  python stock_detail_panel.py enrich <symbol>
    读取最近一次扫描 payload → 现算 accumulation → 输出 {"ok":true,"payload":{...增强后...}}
"""
from __future__ import annotations

import json
import os
import sys
from pathlib import Path

REPO = Path(os.environ.get("MYSTERY_REPO_DIR", "/home/ubuntu/stock/czsc_mi"))
sys.path.insert(0, str(REPO))


def _db():
    from mystery.store.db import MysteryDB
    return MysteryDB()


def cmd_enrich(symbol: str) -> int:
    # 与 Rust latest_payload 完全同口径：scan_results WHERE symbol=? ORDER BY job_id DESC LIMIT 1
    import sqlite3
    db_path = os.environ.get("MYSTERY_DB_PATH", "/home/ubuntu/stock/data/db/mystery_cache.db")
    payload = None
    try:
        conn = sqlite3.connect(f"file:{db_path}?mode=ro", uri=True)
        cur = conn.execute(
            "SELECT payload_json FROM scan_results WHERE symbol=? ORDER BY job_id DESC LIMIT 1",
            (symbol,))
        r = cur.fetchone()
        if r and r[0]:
            payload = json.loads(r[0])
        conn.close()
    except Exception as exc:  # noqa: BLE001
        print(json.dumps({"ok": False, "error": f"db: {exc}"}, ensure_ascii=False))
        return 0
    if not isinstance(payload, dict):
        print(json.dumps({"ok": False, "error": "no payload", "symbol": symbol}, ensure_ascii=False))
        return 0

    # 现算吸筹（原版纯函数，口径零偏差）
    try:
        from mystery.core.accumulation import accumulation_from_result
        acc = accumulation_from_result(payload, name=payload.get("name") or "")
    except Exception as exc:  # noqa: BLE001
        acc = {}
    if acc:
        payload["accumulation"] = acc

    print(json.dumps({"ok": True, "symbol": symbol, "payload": payload}, ensure_ascii=False, default=str))
    return 0


def main() -> int:
    argv = sys.argv[1:]
    if not argv:
        print(json.dumps({"ok": False, "error": "missing subcommand"}, ensure_ascii=False))
        return 0
    cmd = argv[0]
    if cmd == "enrich" and len(argv) >= 2:
        return cmd_enrich(argv[1])
    print(json.dumps({"ok": False, "error": f"unknown subcommand {cmd}"}, ensure_ascii=False))
    return 0


if __name__ == "__main__":
    raise SystemExit(main())

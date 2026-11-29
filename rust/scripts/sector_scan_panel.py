#!/usr/bin/env python3
"""W223 板块成分股扫描桥接（复用原版 scan_market，口径零偏差）。

Rust CLI 的 --board 走 tdx_local 自选板块口径（codes_of_board），与板块钻取页的
行业/概念板块成分股口径（get_sector_stocks + scan_type=sector:{name}）不同，
因此这里直接调用原版 service 函数，保证与 Streamlit 板块页完全同口径。

子命令：
  stocks <code>                只读：板块成分股（缺失时按 W175 自动同步兜底）
  top10 <code> <name>          写：同步扫描前 10 只成分股，输出 rows JSON
                               （对齐原版「分析板块成分股 Top10」）
  bg <code> <name> <task_id>   写：后台扫描全部成分股，进度/终态写 bg_task_log
                               （对齐原版「后台扫描全部成分股」的 _bg_launch）

所有写入（scan_jobs/scan_results/bg_task_log）均由原版 scan_market / bg_task_log
负责，Rust 端不重写任何业务口径，只做参数白名单与日志捕获。
"""
from __future__ import annotations

import json
import os
import re
import sys
import time
from pathlib import Path

# 让脚本可按绝对路径执行时仍能 import mystery（生产 venv 已装包，此处兜底 repo 根）。
_REPO = os.environ.get("MYSTERY_REPO_DIR") or "/home/ubuntu/stock/czsc_mi"
if _REPO and _REPO not in sys.path:
    sys.path.insert(0, _REPO)

from mystery.services.analyze import AnalysisService  # noqa: E402
from mystery.config import load_config  # noqa: E402
from mystery.services.scan import scan_market  # noqa: E402
from mystery.services import bg_task_log  # noqa: E402
from mystery.store.db import MysteryDB  # noqa: E402

_AUTOSYNC_TTL = 300
_CODE_RE = re.compile(r"^[0-9]{6}$")


def _svc():
    return AnalysisService(load_config())


def _db_path() -> str:
    return os.environ.get("MYSTERY_DB_PATH") or MysteryDB().db_path


def _stocks(code: str):
    """W175：先读本地成分股，为空则经 fuyao 同步一次再回读；异常降级空列表。"""
    svc = _svc()
    stocks = svc.market.db.get_sector_stocks(code)
    if stocks:
        return stocks
    try:
        from mystery.services.sync import sync_sector_constituents
        out = sync_sector_constituents(code, cfg=load_config())
        if out.get("written"):
            return svc.market.db.get_sector_stocks(code)
    except Exception as exc:  # noqa: BLE001 自动同步失败降级，不阻塞
        print(f"[sector_scan] 成分股自动同步失败 {code}: {exc}", file=sys.stderr)
    return []


def _validate(code: str, name: str) -> None:
    if not _CODE_RE.match(code or ""):
        raise ValueError("板块代码须为 6 位数字")
    if not name or len(name) > 40 or any(ch in name for ch in "\r\n\t"):
        raise ValueError("板块名称非法")


def _rows_json(rows):
    """扫描结果是 list[dict]，含 datetime 等不可序列化对象 → default=str。"""
    return json.dumps(rows, ensure_ascii=False, default=str)


def cmd_stocks(code: str) -> int:
    if not _CODE_RE.match(code or ""):
        print(json.dumps({"ok": False, "error": "板块代码须为 6 位数字"}, ensure_ascii=False))
        return 2
    stocks = _stocks(code)
    print(json.dumps({"ok": True, "code": code, "n": len(stocks),
                      "stocks": stocks}, ensure_ascii=False))
    return 0


def cmd_top10(code: str, name: str) -> int:
    _validate(code, name)
    stocks = _stocks(code)[:10]
    if not stocks:
        print(json.dumps({"ok": False, "error": "板块无成分股（含自动同步仍为空）"},
                         ensure_ascii=False))
        return 3
    rows = scan_market(universe=stocks, include_detail=False,
                       scan_type=f"sector:{name}")
    print(json.dumps({"ok": True, "code": code, "name": name, "n": len(rows),
                      "rows": rows}, ensure_ascii=False, default=str))
    return 0


def cmd_bg(code: str, name: str, task_id: str) -> int:
    _validate(code, name)
    if not re.match(r"^[0-9a-f]{8}$", task_id or ""):
        print(f"[sector_scan] 非法 task_id: {task_id}", file=sys.stderr)
        return 2
    dbp = _db_path()
    bg_task_log.ensure_table(dbp)
    stocks = _stocks(code)
    if not stocks:
        bg_task_log.log_finish(dbp, task_id, "error", error="板块无成分股")
        print(f"[sector_scan] 板块 {code} 无成分股", file=sys.stderr)
        return 3

    holder: list = []
    _last = {"ts": 0.0, "done": -1}

    def _cb(done, total, stage=""):
        now = time.time()
        if now - _last["ts"] >= 5.0 or done - _last["done"] >= 50:
            _last["ts"], _last["done"] = now, done
            bg_task_log.log_progress(dbp, task_id, done, total, stage)

    status = "done"
    err = ""
    n = 0
    try:
        rows = scan_market(universe=stocks, include_detail=True,
                           scan_type=f"sector:{name}",
                           progress_cb=_cb, job_holder=holder)
        n = len(rows or [])
    except Exception as exc:  # noqa: BLE001
        status, err = "error", str(exc)[:300]
        print(f"[sector_scan] 扫描异常: {exc}", file=sys.stderr)
    job_id = holder[0] if holder else None
    bg_task_log.log_finish(dbp, task_id, status, job_id=job_id,
                           n_results=n, error=err)
    print(json.dumps({"ok": status == "done", "task_id": task_id,
                      "status": status, "n": n, "job_id": job_id,
                      "error": err}, ensure_ascii=False))
    return 0 if status == "done" else 1


def main() -> int:
    if len(sys.argv) < 2:
        print(__doc__)
        return 2
    cmd = sys.argv[1]
    try:
        if cmd == "stocks" and len(sys.argv) >= 3:
            return cmd_stocks(sys.argv[2])
        if cmd == "top10" and len(sys.argv) >= 4:
            return cmd_top10(sys.argv[2], sys.argv[3])
        if cmd == "bg" and len(sys.argv) >= 5:
            # 第 6/7 位为 Rust 附加的 `--bg-task-id <id>` 终止标记（供 pkill 兜底命中），
            # 这里只做一致性校验，不参与业务逻辑。
            if len(sys.argv) >= 7 and sys.argv[5] == "--bg-task-id" and sys.argv[6] != sys.argv[4]:
                print(json.dumps({"ok": False, "error": "task_id 终止标记不一致"}, ensure_ascii=False))
                return 2
            return cmd_bg(sys.argv[2], sys.argv[3], sys.argv[4])
    except ValueError as e:
        print(json.dumps({"ok": False, "error": str(e)}, ensure_ascii=False))
        return 2
    print(__doc__)
    return 2


if __name__ == "__main__":
    sys.exit(main())

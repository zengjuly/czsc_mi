#!/usr/bin/env python3
# -*- coding: utf-8 -*-
"""watchlist_panel.py — Rust server 复用的「自选股管理」读写桥接（W219）。

设计原则：口径单一来源。所有导入/导出/板块同步/持仓/增删全部调用原版
``mystery.services.watchlist`` 的函数，本脚本不重复定义任何逻辑，只做
白名单分发 + 备份留痕 + JSON 聚合。

子命令：
  overview                                   只读：已同步板块/可用板块/只数/持仓数
  export <fmt>                               只读：导出文本（json/csv/txt/ths/tdx）
  import <fmt> <mode> <text_b64> <bkdir>     写：base64 文本导入，写前备份
  import-tdx <bkdir>                         写：从通达信 zxg.blk 导入，写前备份
  sync-boards <boards_json> <force> <dry> <bkdir>  写：同步自选板块，写前备份
  refresh-board-names <bkdir>                写：刷新板块展示名，写前备份
  hold <codes_json> <on|off> <bkdir>         写：批量标记持仓，写前备份
  add <code> <name> <source> <bkdir>         写：加入自选，写前备份
  remove <code> <bkdir>                      写：移出自选，写前备份

写操作 stdout 恒为单行 JSON：{"ok": bool, "data": {...}, "backup": [...], "error": ...}
只读操作 stdout 恒为单行 JSON：{"ok": bool, "data": {...}, "error": ...}
"""
import base64
import json
import os
import shutil
import sys
from datetime import datetime
from pathlib import Path

from mystery.config import load_config
from mystery.services import watchlist as W

EXPORT_FMTS = ("json", "csv", "txt", "ths", "tdx")
IMPORT_FMTS = ("auto", "json", "csv", "txt", "ths", "tdx")
IMPORT_MODES = ("merge", "replace")


def _out(ok, data=None, backup=None, error=""):
    r = {"ok": bool(ok), "data": data or {}, "backup": backup or [], "error": str(error or "")}
    sys.stdout.write(json.dumps(r, ensure_ascii=False))
    return 0 if ok else 1


def _data_files():
    """原版 watchlist 模块实际使用的两个数据文件路径。"""
    wl = Path(os.environ.get(
        "MYSTERY_WATCHLIST",
        str(Path(W.__file__).resolve().parents[2] / "data" / "watchlist.json")))
    bd = Path(os.environ.get(
        "MYSTERY_TDX_BOARDS",
        str(Path(W.__file__).resolve().parents[2] / "data" / "tdx_boards.json")))
    return [p for p in (wl, bd) if p.exists()]


def _backup(bkdir):
    """写前备份 watchlist.json / tdx_boards.json 到备份目录（带时间戳），返回备份清单。"""
    saved = []
    if not bkdir:
        return saved
    ts = datetime.now().strftime("%Y%m%d-%H%M%S-%f")
    dst_dir = Path(bkdir)
    try:
        dst_dir.mkdir(parents=True, exist_ok=True)
    except Exception:
        return saved
    for p in _data_files():
        try:
            dst = dst_dir / f"W219_{ts}_{p.name}"
            shutil.copy2(str(p), str(dst))
            saved.append(str(dst))
        except Exception as e:
            sys.stderr.write(f"[backup] {p}: {e}\n")
    return saved


def do_overview():
    cfg = load_config()
    synced = W.list_tdx_boards()
    available = []
    try:
        available = W.list_tdx_board_names(cfg)
    except Exception as e:
        sys.stderr.write(f"[overview available] {e}\n")
    board_counts = {}
    snap = W.load_tdx_boards() or {}
    for b in synced:
        board_counts[b] = len(W.codes_of_board(b, snap))
    held = []
    try:
        held = W.held_codes()
    except Exception:
        pass
    items = W.load_watchlist_items()
    return _out(True, {
        "watchlist_total": len(items),
        "held_total": len(held),
        "synced_boards": synced,
        "board_counts": board_counts,
        "available_tdx_boards": available,
    })


def do_export(fmt):
    if fmt not in EXPORT_FMTS:
        return _out(False, error=f"不支持的导出格式: {fmt}")
    text = W.export_watchlist(fmt)
    return _out(True, {"fmt": fmt, "text": text, "chars": len(text)})


def do_import(fmt, mode, text_b64, bkdir):
    if fmt not in IMPORT_FMTS or mode not in IMPORT_MODES:
        return _out(False, error=f"非法参数 fmt={fmt} mode={mode}")
    text = base64.b64decode(text_b64.encode("ascii")).decode("utf-8-sig")
    backup = _backup(bkdir)
    r = W.import_watchlist(text, fmt=fmt, mode=mode)
    return _out(True, r, backup)


def do_import_tdx(bkdir):
    backup = _backup(bkdir)
    r = W.import_from_tdx(load_config())
    if not r.get("path"):
        return _out(False, {"result": r}, backup, "未找到通达信 zxg.blk")
    return _out(True, r, backup)


def do_sync_boards(boards_json, force, dry, bkdir):
    boards = json.loads(boards_json)
    if boards is not None and not isinstance(boards, list):
        return _out(False, error="boards 必须是数组或 null")
    force = str(force).lower() == "true"
    dry = str(dry).lower() == "true"
    backup = [] if dry else _backup(bkdir)
    r = W.sync_tdx_boards(load_config(), boards=boards, force_full=force, dry_run=dry)
    return _out(True, r, backup)


def do_refresh_board_names(bkdir):
    backup = _backup(bkdir)
    r = W.refresh_board_names(load_config())
    return _out(bool(r.get("ok")), r, backup, "" if r.get("ok") else "刷新失败")


def do_hold(codes_json, onoff, bkdir):
    codes = json.loads(codes_json)
    if not isinstance(codes, list):
        return _out(False, error="codes 必须是数组")
    held = onoff == "on"
    backup = _backup(bkdir)
    n = W.set_held_many(codes, held=held)
    return _out(True, {"changed": n, "held": held, "codes": codes}, backup)


def do_add(code, name, source, bkdir):
    if not code or len(code) > 16 or any(ch in code for ch in "\n\r\t;"):
        return _out(False, error="非法代码")
    backup = _backup(bkdir)
    items = W.add_to_watchlist(code, name=name or "", source=source or "manual")
    return _out(True, {"total": len(items), "symbol": code}, backup)


def do_remove(code, bkdir):
    if not code or len(code) > 16 or any(ch in code for ch in "\n\r\t;"):
        return _out(False, error="非法代码")
    backup = _backup(bkdir)
    items = W.remove_from_watchlist(code)
    return _out(True, {"total": len(items), "symbol": code}, backup)


def main():
    args = sys.argv[1:]
    if not args:
        sys.exit(_out(False, error="缺少子命令"))
    cmd = args[0]
    try:
        if cmd == "overview":
            sys.exit(do_overview())
        if cmd == "export" and len(args) >= 2:
            sys.exit(do_export(args[1]))
        if cmd == "import" and len(args) >= 5:
            sys.exit(do_import(args[1], args[2], args[3], args[4]))
        if cmd == "import-tdx" and len(args) >= 2:
            sys.exit(do_import_tdx(args[1]))
        if cmd == "sync-boards" and len(args) >= 5:
            sys.exit(do_sync_boards(args[1], args[2], args[3], args[4]))
        if cmd == "refresh-board-names" and len(args) >= 2:
            sys.exit(do_refresh_board_names(args[1]))
        if cmd == "hold" and len(args) >= 4:
            sys.exit(do_hold(args[1], args[2], args[3]))
        if cmd == "add" and len(args) >= 5:
            sys.exit(do_add(args[1], args[2], args[3], args[4]))
        if cmd == "remove" and len(args) >= 3:
            sys.exit(do_remove(args[1], args[2]))
        sys.exit(_out(False, error=f"未知子命令或参数不足: {cmd}"))
    except Exception as e:
        sys.stderr.write(f"[watchlist_panel] {type(e).__name__}: {e}\n")
        sys.exit(_out(False, error=f"{type(e).__name__}: {e}"))


if __name__ == "__main__":
    main()

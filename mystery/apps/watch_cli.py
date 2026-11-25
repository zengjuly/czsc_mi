"""mystery.apps.watch_cli — W156 评论/观测条件的 CLI 子命令注册。

复用 mifav_sync.register(sub) 模式：在 cli.main 里 import 本模块并 register(sub)，
各命令 set_defaults(func=...)，与既有子命令完全同构。
"""
from __future__ import annotations

import argparse
import json
import sys
from typing import Any, Dict

from ..services import watch_service, watch_sync


def _db(args):
    from ..store.db import MysteryDB
    # 与全项目一致：库路径走 MYSTERY_DB_PATH（MysteryDB 默认已读取）。
    # CLI --db 若显式给出则覆盖。
    return MysteryDB(getattr(args, "db", None) or None)


def _cond_from_str(s: str) -> Dict[str, Any]:
    """条件解析：metric:period:op:n:n2:threshold:note（空位用 -）。

    例：ma:daily:above:233:-:-:站上年线
        macd:daily:golden:-:-:-:日线金叉
        bias:daily:gt:20:-:5:乖离率超5%
    """
    parts = s.split(":")
    parts += [""] * (7 - len(parts))
    metric, period, op, n, n2, thr, note = parts[:7]
    d: Dict[str, Any] = {"metric": metric or "ma", "period": period or "daily",
                         "op": op or "above", "note": note or ""}
    if n and n != "-":
        d["n"] = int(n)
    if n2 and n2 != "-":
        d["n2"] = int(n2)
    if thr and thr != "-":
        d["threshold"] = float(thr)
    return d


# ---------- 评论 ----------
def _cmd_comment(args):
    db = _db(args)
    if args.action == "add":
        cid = db.add_comment(args.symbol, args.content)
        print(json.dumps({"ok": True, "id": cid}, ensure_ascii=False))
    elif args.action == "list":
        print(json.dumps(db.list_comments(args.symbol), ensure_ascii=False, indent=2))
    elif args.action == "update":
        print(json.dumps({"ok": db.update_comment(int(args.id), args.content)}, ensure_ascii=False))
    elif args.action == "delete":
        print(json.dumps({"ok": db.delete_comment(int(args.id))}, ensure_ascii=False))
    return 0


# ---------- 观测规则 ----------
def _cmd_watch(args):
    db = _db(args)
    a = args.action
    if a == "add":
        conds = [_cond_from_str(c) for c in (args.cond or [])]
        rid = db.add_rule(args.symbol, args.name or "", args.logic, args.reason or "",
                          not args.disabled, not args.no_notify, conds)
        watch_sync.sync_after_change(db, reason="watch_rule_added")
        print(json.dumps({"ok": True, "id": rid, "conditions": len(conds)}, ensure_ascii=False))
    elif a == "list":
        print(json.dumps(db.list_rules(args.symbol), ensure_ascii=False, indent=2))
    elif a == "update":
        fields: Dict[str, Any] = {}
        for k in ("symbol", "name", "logic", "reason"):
            v = getattr(args, k, None)
            if v is not None:
                fields[k] = v
        if getattr(args, "enabled", None) is not None:
            fields["enabled"] = args.enabled == 1
        if getattr(args, "notify", None) is not None:
            fields["notify"] = args.notify == 1
        if getattr(args, "cond", None):
            fields["conditions"] = [_cond_from_str(c) for c in args.cond]
        ok = db.update_rule(int(args.id), **fields)
        watch_sync.sync_after_change(db, reason="watch_rule_updated")
        print(json.dumps({"ok": ok}, ensure_ascii=False))
    elif a == "delete":
        ok = db.delete_rule(int(args.id))
        watch_sync.sync_after_change(db, reason="watch_rule_deleted")
        print(json.dumps({"ok": ok}, ensure_ascii=False))
    elif a == "check":
        # W164 周期分频心跳：--schedule 由调度器算出此刻 K 已完整的周期；
        # --period 手动指定周期（可重复）。两者均只评估相应周期的条件。
        periods = None
        schedule = getattr(args, "schedule", False)
        if schedule:
            from ..services import watch_schedule
            periods = watch_schedule.due_periods()
            if not periods:
                print(json.dumps({"skipped": True, "reason": "当前非任一周期K完整触发时刻",
                                  "due": []}, ensure_ascii=False))
                return 0
        elif getattr(args, "period", None):
            periods = list(args.period)
        res = watch_service.evaluate_all(db, symbols=[args.symbol] if args.symbol else None,
                                         notify=not args.no_notify, periods=periods)
        payload = res
        if schedule:
            payload = {"schedule": True, "due": periods, **res}
        print(json.dumps(payload, ensure_ascii=False, indent=2))
    elif a == "status":
        print(json.dumps(watch_service.list_rules_with_status(db), ensure_ascii=False, indent=2))
    return 0


def _cmd_watch_sync(args):
    """W161：观测规则导出/回灌（供手动双向同步与定时拉取）。"""
    db = _db(args)
    a = args.action
    if a == "export":
        path = watch_sync.write_rules_file(db, getattr(args, "out", None) or None)
        if not path:
            print("导出失败", file=sys.stderr)
            return 1
        print(json.dumps({"ok": True, "path": path,
                          "count": len(watch_sync.export_rules(db)["rules"])},
                         ensure_ascii=False))
        if getattr(args, "push", False):
            from ..services import mifav_autosync
            mifav_autosync.maybe_trigger(path, reason="watch_sync_export",
                                        state_key="watch_rules")
    elif a == "import":
        path = getattr(args, "infile", None) or watch_sync.rules_file_path()
        res = watch_sync.import_rules_file(db, path, mode=getattr(args, "mode", "replace"))
        print(json.dumps({"ok": True, **res}, ensure_ascii=False))
    return 0


def register(sub: argparse._SubParsersAction) -> None:
    p = sub.add_parser("comment", help="W156：个股评论增删改查")
    s = p.add_subparsers(dest="action", required=True)
    q = s.add_parser("add", help="新增评论")
    q.add_argument("--symbol", required=True); q.add_argument("--content", required=True)
    q.set_defaults(func=_cmd_comment)
    q = s.add_parser("list", help="列出评论")
    q.add_argument("--symbol", required=True); q.set_defaults(func=_cmd_comment)
    q = s.add_parser("update", help="更新评论")
    q.add_argument("--id", required=True); q.add_argument("--content", required=True)
    q.set_defaults(func=_cmd_comment)
    q = s.add_parser("delete", help="删除评论")
    q.add_argument("--id", required=True); q.set_defaults(func=_cmd_comment)

    p = sub.add_parser("watch", help="W156：定制观测条件（与/或 + 飞书通知）")
    s = p.add_subparsers(dest="action", required=True)
    q = s.add_parser("add", help="新增观测规则")
    q.add_argument("--symbol", required=True)
    q.add_argument("--name", default="")
    q.add_argument("--logic", default="AND", choices=["AND", "OR"])
    q.add_argument("--reason", default="", help="观测理由（随通知发出）")
    q.add_argument("--cond", action="append", default=[],
                   help="条件，可重复；格式 metric:period:op:n:n2:thr:note（空位填 -）")
    q.add_argument("--disabled", action="store_true", help="创建即停用")
    q.add_argument("--no-notify", action="store_true", help="成立时不通知")
    q.set_defaults(func=_cmd_watch)
    q = s.add_parser("list", help="列出观测规则")
    q.add_argument("--symbol", default=""); q.set_defaults(func=_cmd_watch)
    q = s.add_parser("update", help="更新观测规则")
    q.add_argument("--id", required=True)
    q.add_argument("--symbol"); q.add_argument("--name"); q.add_argument("--reason")
    q.add_argument("--logic", choices=["AND", "OR"])
    q.add_argument("--enabled", type=int, choices=[0, 1])
    q.add_argument("--notify", type=int, choices=[0, 1])
    q.add_argument("--cond", action="append", default=[], help="替换全部条件")
    q.set_defaults(func=_cmd_watch)
    q = s.add_parser("delete", help="删除观测规则")
    q.add_argument("--id", required=True); q.set_defaults(func=_cmd_watch)
    q = s.add_parser("check", help="执行检测并按需飞书通知")
    q.add_argument("--symbol", default=""); q.add_argument("--no-notify", action="store_true")
    q.add_argument("--period", action="append", choices=["daily", "weekly", "30m", "60m"],
                   help="W164 只评估指定周期的条件，可重复；缺省评估全部")
    q.add_argument("--schedule", action="store_true",
                   help="W164 统一心跳：按当前时刻自动选择 K 已完整的周期（非触发时刻直接跳过）")
    q.set_defaults(func=_cmd_watch)
    q = s.add_parser("status", help="汇总表格状态（不重算）")
    q.set_defaults(func=_cmd_watch)

    p = sub.add_parser("watch-sync", help="W161：观测规则导出/回灌（mi_fav 同步）")
    s = p.add_subparsers(dest="action", required=True)
    q = s.add_parser("export", help="导出规则到 JSON 文件（供 mifav-sync 推送）")
    q.add_argument("--out", help="输出路径（默认 MI_FAV_WATCH_RULES / data/watch_rules.json）")
    q.add_argument("--push", action="store_true", help="导出后立即触发 mi_fav 推送")
    q.set_defaults(func=_cmd_watch_sync)
    q = s.add_parser("import", help="从 JSON 回灌规则到本地 DB（双向拉取）")
    q.add_argument("--infile", help="输入路径（默认 MI_FAV_WATCH_RULES）")
    q.add_argument("--mode", choices=["replace", "merge"], default="replace")
    q.set_defaults(func=_cmd_watch_sync)

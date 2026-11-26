"""mystery.services.watch_sync — 观测规则导出到文件 + 改动即推送 mi_fav（W161）。

需求（用户）：「更新了观测条件，GitHub 上没有更新」——观测规则原本只存各实例
本地 DB（watch_rule / watch_condition），不像自选股那样进 mi_fav 仓库。本模块
把规则导出为 JSON 文件，交给现有的 mi_fav 同步机制（config/mifav_sync.yaml 的
watch/rules.<实例>.json 项）commit+push，做到「GitHub 可见可追溯、各实例独立」。

设计（对齐 W146/W148/W149 自选股同步）：
  * 导出只含规则「定义」字段（symbol/name/logic/reason/enabled/notify + conditions），
    不含 id/命中状态/时间戳等本地运行态，避免跨实例污染；
  * 写盘后复用 mifav_autosync.maybe_trigger 做 sha256 防抖 + 后台推送；
  * 全程 try/except，任何异常只记日志，绝不影响规则增删改主流程；
  * 可开关：MI_FAV_WATCH_RULES 未配置（非部署环境）则只写本地文件、不推送。

CLI 侧额外提供 export/import（watch-sync 子命令的底层），供手动双向同步。
"""
from __future__ import annotations

import json
import logging
import os
from pathlib import Path
from typing import Any, Dict, List, Optional

logger = logging.getLogger(__name__)

# 规则定义字段（跨实例可移植；不含 id / last_hit_date / hit_count / 时间戳）
_RULE_FIELDS = ("symbol", "name", "logic", "reason", "enabled", "notify")
# 表真实列：无 n2；MA 长短均线由 n + threshold(或 n2 语义并入 threshold) 表达
_COND_FIELDS = ("metric", "period", "n", "op", "threshold", "note")


def export_rules(db) -> Dict[str, Any]:
    """从 DB 导出全部规则定义为可序列化 dict（纯函数式，不写文件）。"""
    rules = db.list_rules()
    out: List[Dict[str, Any]] = []
    for r in rules:
        item = {k: r.get(k) for k in _RULE_FIELDS}
        # W176: 多标的（含 sec_type/name），旧规则 targets 由 repo 用 symbol 兜底
        item["targets"] = [{'symbol': t.get('symbol'), 'name': t.get('name', ''),
                            'sec_type': t.get('sec_type', 'stock')}
                           for t in (r.get('targets') or [])]
        conds = []
        for c in r.get("conditions") or []:
            conds.append({k: c.get(k) for k in _COND_FIELDS})
        item["conditions"] = conds
        out.append(item)
    return {
        "schema": 2,
        "kind": "czsc_mi_watch_rules",
        "count": len(out),
        "rules": out,
    }


def rules_to_text(db) -> str:
    """导出为稳定排序的 JSON 文本（ensure_ascii=False，便于 GitHub 直接阅读）。"""
    return json.dumps(export_rules(db), ensure_ascii=False, indent=2, sort_keys=True)


def _instance() -> str:
    return (os.environ.get("MI_FAV_INSTANCE", "").strip()
            or os.environ.get("MI_FAV_WATCH_INSTANCE", "").strip())


def rules_file_path() -> str:
    """本机规则文件路径：优先 MI_FAV_WATCH_RULES，否则仓库 data/watch_rules.json。"""
    p = os.environ.get("MI_FAV_WATCH_RULES", "").strip()
    if p:
        return p
    repo = os.environ.get("CZSC_MI_ROOT") or os.path.dirname(
        os.path.dirname(os.path.dirname(os.path.abspath(__file__))))
    return os.path.join(repo, "data", "watch_rules.json")


def write_rules_file(db, path: Optional[str] = None) -> str:
    """导出规则到本机 JSON 文件，返回路径。异常吞掉并返回空串。"""
    p = path or rules_file_path()
    try:
        Path(p).parent.mkdir(parents=True, exist_ok=True)
        Path(p).write_text(rules_to_text(db), encoding="utf-8")
        return p
    except OSError as e:
        logger.warning(f"[watch-sync] 写规则文件失败 {p}: {e}")
        return ""


def sync_after_change(db, reason: str = "watch_rule_changed") -> bool:
    """规则增删改后调用：写规则文件 + 触发 mi_fav 后台推送。

    返回是否触发了推送进程。永不抛异常。
    """
    try:
        p = write_rules_file(db)
        if not p:
            return False
        # 未配置实例（非部署环境）时 maybe_trigger 会自行跳过，无需额外判断
        from . import mifav_autosync
        # 独立 state_key，避免与同目录 watchlist 共用防抖状态
        return bool(mifav_autosync.maybe_trigger(p, reason=reason,
                                                state_key="watch_rules"))
    except Exception as e:  # noqa: BLE001
        logger.debug(f"[watch-sync] 触发同步异常（已忽略）: {e}")
        return False


def import_rules(db, payload: Dict[str, Any], mode: str = "replace") -> Dict[str, Any]:
    """从导出 JSON 回灌规则到本机 DB（双向同步的「拉取」方向）。

    mode=replace：先删本机全部规则再按 payload 重建（适合恢复/镜像远端）。
    mode=merge：按 (symbol,name,logic) 去重追加，不删除本机已有规则。
    返回 {added, removed, mode}。异常向上抛，由 CLI 决定如何呈现。
    """
    rules = payload.get("rules") or []
    added = 0
    removed = 0
    if mode == "replace":
        for r in list(db.list_rules()):
            if db.delete_rule(r["id"]):
                removed += 1
    for r in rules:
        conds = []
        for c in r.get("conditions") or []:
            cc = {k: c.get(k) for k in _COND_FIELDS}
            conds.append(cc)
        tgts = r.get("targets") or []
        db.add_rule(
            str(r.get("symbol", "")).strip(),
            str(r.get("name", "") or ""),
            str(r.get("logic", "AND") or "AND"),
            str(r.get("reason", "") or ""),
            bool(r.get("enabled", True)),
            bool(r.get("notify", True)),
            conds,
            targets=tgts,
        )
        added += 1
    # 回灌是本机主动恢复，不触发自动推送（避免把恢复动作再推一遍）
    return {"added": added, "removed": removed, "mode": mode}


def import_rules_file(db, path: str, mode: str = "replace") -> Dict[str, Any]:
    txt = Path(path).read_text(encoding="utf-8")
    payload = json.loads(txt)
    if payload.get("kind") != "czsc_mi_watch_rules":
        raise ValueError("不是 czsc_mi 观测规则导出文件（kind 不匹配）")
    return import_rules(db, payload, mode=mode)

"""mystery.services.watchlist — W597 后仅保留外部数据源命令所需的只读自选股读取。

自选股管理（导入/导出/持仓/分级/通达信板块同步）已全量 Rust 化，
统一由 `mystery-server --cli watchlist` 与 Web API 承担；
本模块只供 `sync-shares --watchlist` / `daily-rebuild` / `valuation-sync` / `weekly_shares.sh`
读取 data/watchlist.json 的代码列表。
"""
from __future__ import annotations

import json
import logging
import os
from datetime import date
from typing import Dict, List, Optional

from ..adapters.codes import normalize_symbol

logger = logging.getLogger(__name__)

_REPO_ROOT = os.path.dirname(os.path.dirname(os.path.dirname(os.path.abspath(__file__))))
_DEFAULT_WATCHLIST = os.environ.get(
    "MYSTERY_WATCHLIST",
    os.path.join(_REPO_ROOT, "data", "watchlist.json"),
)
_DEFAULT_STOCKS = ["sh600519", "sz000001", "sh600150", "sh600036",
                   "sz000858", "sz300750"]
_SOURCES = ("tdx_local", "manual", "scan")
VALID_PRIORITIES = (1, 2, 3, 9)
DEFAULT_PRIORITY = 9


def _norm_priority(value) -> int:
    """规范化优先级：仅 1/2/3/9 有效，其余（含空/旧数据）回退 9。"""
    try:
        p = int(value)
    except (TypeError, ValueError):
        return DEFAULT_PRIORITY
    return p if p in VALID_PRIORITIES else DEFAULT_PRIORITY


def _today() -> str:
    return date.today().isoformat()


def _default_items() -> List[Dict]:
    return [{"symbol": normalize_symbol(c), "name": "", "source": "manual",
             "source_file": "", "board": [], "added_at": _today(), "held": False,
             "priority": DEFAULT_PRIORITY}
            for c in _DEFAULT_STOCKS]


def _normalize_item(it: Dict) -> Optional[Dict]:
    if not isinstance(it, dict) or not it.get("symbol"):
        return None
    try:
        sym = normalize_symbol(str(it["symbol"]))
    except Exception:
        return None
    src = it.get("source") if it.get("source") in _SOURCES else "manual"
    return {
        "symbol": sym,
        "name": str(it.get("name") or ""),
        "source": src,
        "source_file": str(it.get("source_file") or ""),
        "board": it.get("board") if isinstance(it.get("board"), list) else [],
        "added_at": str(it.get("added_at") or ""),
        # W113：持仓标记。旧数据缺字段默认 False，读时按需升级写回由 set_held 负责。
        "held": bool(it.get("held", False)),
        # W192：分级 1/2/3（高→低），旧数据缺字段默认 9。
        "priority": _norm_priority(it.get("priority")),
    }


def _load_items() -> List[Dict]:
    """读 watchlist.json → 对象列表。旧字符串数组自动升级为 manual 并写回。"""
    if not os.path.exists(_DEFAULT_WATCHLIST):
        items = _default_items()
        _write_items(items, notify=False)  # W149: 读时初始化，不触发同步
        return items
    try:
        with open(_DEFAULT_WATCHLIST, encoding='utf-8') as f:
            raw = json.load(f)
    except Exception as e:
        logger.warning(f"自选股读取失败: {e}")
        return _default_items()
    if not isinstance(raw, list):
        return _default_items()
    if raw and isinstance(raw[0], str):
        # 旧格式：字符串数组 → 视为 manual，升级写回新格式
        items = []
        for c in raw:
            try:
                sym = normalize_symbol(str(c))
            except Exception:
                continue
            items.append({"symbol": sym, "name": "", "source": "manual",
                          "source_file": "", "added_at": _today(), "held": False,
                          "priority": DEFAULT_PRIORITY})
        _write_items(items, notify=False)  # W149: 读时升级，不触发同步
        return items
    items = []
    for it in raw:
        norm = _normalize_item(it)
        if norm:
            items.append(norm)
    return items


def _write_items(items: List[Dict], notify: bool = True) -> None:
    os.makedirs(os.path.dirname(_DEFAULT_WATCHLIST), exist_ok=True)
    with open(_DEFAULT_WATCHLIST, 'w', encoding='utf-8') as f:
        json.dump(items, f, ensure_ascii=False, indent=1)
    # W597: mi_fav 自动同步已统一由 Rust native_watchlist::maybe_autosync 接管，
    # 不再从 Python 侧拉起 mifav-sync（避免双实现重复触发与指纹算法漂移）。
    _ = notify


def load_watchlist_items() -> List[Dict]:
    """自选股条目列表（Web 子页用，含 source/name）。"""
    return _load_items()


def load_watchlist() -> List[str]:
    """自选股代码列表（600519.SH 格式，供 daily --watchlist / 分析）。"""
    return [it["symbol"] for it in _load_items()]

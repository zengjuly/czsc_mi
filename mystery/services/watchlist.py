"""mystery.services.watchlist — 自选股管理 + 股票名搜索 + 通达信自选导入。

自选股存 data/watchlist.json（gitignore，不入库）；个股页/daily/扫描共用。
新格式（003.md）：对象列表 [{symbol, name, source, source_file, added_at}]。
source 枚举：tdx_local | manual | scan。旧字符串数组读到后自动升级为 manual。
W113：条目新增 held(bool) 持仓标记（缺省 False）；导入导出支持 ths/tdx 券商格式。
W192：条目新增 priority(int) 分级——1/2/3 从高到低，缺省 9（最低）；持仓股
     单独作为最高挡，priority 仅对非持仓股生效。盘中通知按五挡分组。
"""
from __future__ import annotations

import json
import logging
import os
from datetime import date
from typing import Dict, List, Optional

from ..adapters.codes import normalize_symbol
from ..adapters.tdx_local import (find_blk_file, parse_blk_file,
                                  list_blk_files, _board_name_of)

logger = logging.getLogger(__name__)

_REPO_ROOT = os.path.dirname(os.path.dirname(os.path.dirname(os.path.abspath(__file__))))
_DEFAULT_WATCHLIST = os.environ.get(
    "MYSTERY_WATCHLIST",
    os.path.join(_REPO_ROOT, "data", "watchlist.json"),
)
# 通达信自选板块快照（data/ 已被 .gitignore，不入库）。每次同步整体覆盖，
# 保证与 tdx_local 的 blocknew 完全一致。
_DEFAULT_BOARDS_PATH = os.environ.get(
    "MYSTERY_TDX_BOARDS",
    os.path.join(_REPO_ROOT, "data", "tdx_boards.json"),
)
_DEFAULT_STOCKS = ['sh600519', 'sz000001', 'sh600150', 'sh600036',
                   'sz000858', 'sz300750']

_SOURCES = ("tdx_local", "manual", "scan")
SOURCE_LABELS = {
    "tdx_local": "通达信（zxg.blk）",
    "manual": "手工",
    "scan": "扫描加入",
}

# W192自选股分级：1/2/3 从高到低，9 = 默认（最低）；持仓单独为最高挡。
VALID_PRIORITIES = (1, 2, 3, 9)
DEFAULT_PRIORITY = 9
PRIORITY_LABELS = {1: "优先级1", 2: "优先级2", 3: "优先级3", 9: "默认"}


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
    # W149: 用户显式修改自选股后异步触发 mi_fav 同步（改后立即 commit+push）。
    # 读时升级写回传 notify=False，避免首次加载误推默认 6 只覆盖远端真相源。
    if notify:
        try:
            from .mifav_autosync import maybe_trigger
            maybe_trigger(_DEFAULT_WATCHLIST, reason="watchlist_changed")
        except Exception as _e:  # noqa: BLE001
            logger.debug(f"mifav autosync hook 不可用（已忽略）: {_e}")


def load_watchlist_items() -> List[Dict]:
    """自选股条目列表（Web 子页用，含 source/name）。"""
    return _load_items()


def load_watchlist() -> List[str]:
    """自选股代码列表（600519.SH 格式，供 daily --watchlist / 分析）。"""
    return [it["symbol"] for it in _load_items()]


def save_watchlist(codes: List[str]) -> None:
    """兼容旧接口：以代码列表整体覆盖（全部 source=manual）。"""
    today = _today()
    items = []
    for c in codes:
        try:
            sym = normalize_symbol(str(c))
        except Exception:
            continue
        items.append({"symbol": sym, "name": "", "source": "manual",
                      "source_file": "", "board": [], "added_at": today,
                      "held": False, "priority": DEFAULT_PRIORITY})
    _write_items(items)


def add_to_watchlist(code: str, name: str = "", source: str = "manual",
                     source_file: str = "", held: bool = False,
                     priority: int = DEFAULT_PRIORITY) -> List[Dict]:
    """加入自选（source ∈ tdx_local|manual|scan）；已存在则保留原 source/held/priority。"""
    items = _load_items()
    try:
        sym = normalize_symbol(str(code))
    except Exception:
        return items
    if not any(it["symbol"] == sym for it in items):
        items.append({"symbol": sym, "name": name or "",
                      "source": source if source in _SOURCES else "manual",
                      "source_file": source_file or "",
                      "added_at": _today(), "held": bool(held),
                      "priority": _norm_priority(priority)})
        _write_items(items)
    return items


def remove_from_watchlist(code: str) -> List[Dict]:
    try:
        sym = normalize_symbol(str(code))
    except Exception:
        sym = str(code)
    items = [it for it in _load_items() if it["symbol"] != sym]
    _write_items(items)
    return items


def source_label(source: str, source_file: str = "") -> str:
    """来源文案：tdx_local → 通达信（文件名）；manual → 手工；scan → 扫描加入。"""
    if source == "tdx_local":
        return f"通达信（{source_file or 'zxg.blk'}）"
    return SOURCE_LABELS.get(source, "手工")


def import_from_tdx(cfg: Optional[Dict] = None,
                    filename: str = "zxg.blk") -> Dict:
    """从通达信本地自选 .blk 导入（合并不覆盖，只读不写通达信）。

    :return: {imported: int, skipped: int, path: str or ''}
    """
    from ..adapters.tdx_local import find_blk_file, parse_blk_file

    cfg = cfg or {}
    path = (cfg.get("tdx") or {}).get("blocknew") or ""
    if path and not path.endswith(".blk"):
        path = os.path.join(path, filename)
    if not (path and os.path.isfile(path)):
        path = find_blk_file(filename) or ""
    if not path:
        return {"imported": 0, "skipped": 0, "path": ""}

    codes = parse_blk_file(path)
    items = _load_items()
    existing = {it["symbol"] for it in items}

    # 一次性建名称查询（复用 client，避免每只 new MarketDataClient）
    get_name = None
    try:
        from ..adapters.market import MarketDataClient
        get_name = MarketDataClient(cfg).db.get_stock_name
    except Exception:
        get_name = None

    imported = 0
    for sym in codes:
        if sym in existing:
            continue
        name = ""
        if get_name is not None:
            try:
                name = get_name(sym) or ""
            except Exception:
                name = ""
        items.append({"symbol": sym, "name": name or "未知", "source": "tdx_local",
                      "source_file": os.path.basename(path),
                      "added_at": _today(), "held": False,
                      "priority": DEFAULT_PRIORITY})
        existing.add(sym)
        imported += 1
    if imported:
        _write_items(items)
    return {"imported": imported, "skipped": len(codes) - imported,
            "path": path}


# ---------------- 通达信自选板块（多 .blk 同步，与 tdx_local 保持一致） ----------------
def enumerate_tdx_boards(cfg: Optional[Dict] = None) -> Dict[str, Dict]:
    """枚举 tdx_local blocknew 全部 .blk → {板块名: {'file', 'codes'}}。

    只读不写通达信；板块名由文件名推导（zxg→自选股，中文名尽力 GBK 还原）。
    多个 blocknew 目录出现同名板块时，以首个命中目录为准。
    """
    cfg = cfg or {}
    files = list_blk_files()
    # config 直接指定 blocknew 目录时，其下 .blk 作为补充（自动探测之外的兜底）
    extra_dir = (cfg.get("tdx") or {}).get("blocknew")
    if extra_dir and os.path.isdir(extra_dir):
        import glob as _glob
        for fp in sorted(_glob.glob(os.path.join(extra_dir, "*.blk"))):
            if fp not in files:
                files.append(fp)
    out: Dict[str, Dict] = {}
    for fp in files:
        name = _board_name_of(fp)
        if name in out:
            continue
        out[name] = {"file": os.path.basename(fp),
                     "codes": parse_blk_file(fp)}
    return out


def list_tdx_board_names(cfg: Optional[Dict] = None) -> List[str]:
    """仅枚举 tdx_local 全部自选板块名（不解析成分股，供 UI 勾选用，轻量）。"""
    cfg = cfg or {}
    files = list_blk_files()
    extra_dir = (cfg.get("tdx") or {}).get("blocknew")
    if extra_dir and os.path.isdir(extra_dir):
        import glob as _glob
        for fp in sorted(_glob.glob(os.path.join(extra_dir, "*.blk"))):
            if fp not in files:
                files.append(fp)
    out: List[str] = []
    for fp in files:
        name = _board_name_of(fp)
        if name not in out:
            out.append(name)
    return out


def sync_tdx_boards(cfg: Optional[Dict] = None,
                    boards: Optional[List[str]] = None,
                    force_full: bool = False,
                    dry_run: bool = False) -> Dict:
    """从 tdx_local 同步自选板块（默认增量合并，--force-full 才整体覆盖）。

    :param boards: 要同步的板块名列表；None / 空 → 同步全部板块。
        同步后 data/tdx_boards.json 仅含所选板块（与通达信对应板块一致）。
    :param force_full: True → 旧行为：watchlist 中 source=tdx_local 的条目
        整体替换为所选板块并集（丢弃已有 tdx 条目的 added_at 等元信息）。
        False（默认）→ 增量合并：保留仍属所选板块并集的 tdx 条目（仅刷新其
        板块归属），仅按差集增删；绝不整体重写，避免误覆盖手工维护的自选股。
    :param dry_run: True → 仅预览增删差集（watchlist_added/removed），
        不写任何文件，便于确认后再真正执行。
    :return: {synced_at, source_dir, boards:{name:{file,n}}, total,
              selected, force_full, watchlist_added, watchlist_removed}
    """
    from ..adapters.tdx_local import resolve_blocknew_dirs

    cfg = cfg or {}
    dirs = resolve_blocknew_dirs()
    all_boards = enumerate_tdx_boards(cfg)

    # 选定要同步的板块
    if boards:
        selected = [b for b in boards if b in all_boards]
        skipped = [b for b in boards if b not in all_boards]
        if skipped:
            logger.warning("指定同步的板块在 tdx 中不存在，已跳过：%s", skipped)
    else:
        selected = list(all_boards.keys())
    if not selected:
        return {"synced_at": _today(), "source_dir": dirs[0] if dirs else "",
                "boards": {}, "total": 0, "selected": bool(boards),
                "watchlist_added": 0, "watchlist_removed": 0}

    chosen = {name: all_boards[name] for name in selected}
    union = sorted({c for b in chosen.values() for c in b["codes"]})
    synced_at = _today()
    source_dir = dirs[0] if dirs else ""

    # 代码 → 所属板块列表（两条路径共用）
    sym_boards: Dict[str, List[str]] = {}
    for name, b in chosen.items():
        for c in b["codes"]:
            sym_boards.setdefault(c, []).append(name)

    # 1) 板块快照（仅含所选板块，与通达信对应板块一致）
    snap = {
        "synced_at": synced_at,
        "source_dir": source_dir,
        "selected": bool(boards),
        "boards": {name: {"file": b["file"], "codes": b["codes"]}
                   for name, b in chosen.items()},
    }

    # 2) 自选股与 tdx 对齐
    items = _load_items()
    non_tdx = [it for it in items if it.get("source") != "tdx_local"]
    existing_tdx = [it for it in items if it.get("source") == "tdx_local"]
    existing_non_tdx = {it["symbol"] for it in non_tdx}

    get_name = None
    try:
        from ..adapters.market import MarketDataClient
        get_name = MarketDataClient(cfg).db.get_stock_name
    except Exception:
        get_name = None

    def _make_tdx_item(sym: str) -> Dict:
        nm = ""
        if get_name is not None:
            try:
                nm = get_name(sym) or ""
            except Exception:
                nm = ""
        return {"symbol": sym, "name": nm or "未知",
                "source": "tdx_local", "source_file": "",
                "board": sym_boards.get(sym, []),
                "added_at": synced_at, "held": False,
                "priority": DEFAULT_PRIORITY}

    if force_full:
        # 整体覆盖（旧行为）：tdx 来源条目重建为所选板块并集
        new_tdx = [_make_tdx_item(sym) for sym in union
                   if sym not in existing_non_tdx]
        merged = non_tdx + new_tdx
        added = len(new_tdx)
        removed = len([s for s in {it["symbol"] for it in existing_tdx}
                       if s not in union])
    else:
        # 增量合并（默认）：保留仍属 union 的 tdx 条目（刷新其板块归属），
        # 仅增删差集，不整体重写 → 不丢失手工维护以外的 tdx 元信息
        kept = []
        for it in existing_tdx:
            if it["symbol"] in union:
                it["board"] = sym_boards.get(it["symbol"], [])  # 刷新板块归属
                kept.append(it)
        kept_syms = {it["symbol"] for it in kept}
        dropped = [it for it in existing_tdx if it["symbol"] not in union]
        new_syms = [s for s in union if s not in kept_syms
                    and s not in existing_non_tdx]
        new_tdx = [_make_tdx_item(sym) for sym in new_syms]
        merged = non_tdx + kept + new_tdx
        added = len(new_tdx)
        removed = len(dropped)

    if dry_run:
        # 仅预览差集，不写任何文件
        return {
            "dry_run": True,
            "source_dir": source_dir,
            "boards": {name: {"file": b["file"], "n": len(b["codes"])}
                       for name, b in chosen.items()},
            "total": len(union),
            "selected": bool(boards),
            "force_full": force_full,
            "watchlist_added": added,
            "watchlist_removed": removed,
            "snapshot_boards": len(chosen),
        }

    os.makedirs(os.path.dirname(_DEFAULT_BOARDS_PATH), exist_ok=True)
    with open(_DEFAULT_BOARDS_PATH, "w", encoding="utf-8") as f:
        json.dump(snap, f, ensure_ascii=False, indent=1)
    _write_items(merged)

    return {
        "synced_at": synced_at,
        "source_dir": source_dir,
        "boards": {name: {"file": b["file"], "n": len(b["codes"])}
                   for name, b in chosen.items()},
        "total": len(union),
        "selected": bool(boards),
        "force_full": force_full,
        "watchlist_added": added,
        "watchlist_removed": removed,
    }


def load_tdx_boards() -> Optional[Dict]:
    """读板块快照（data/tdx_boards.json）；未同步过返回 None。"""
    if not os.path.exists(_DEFAULT_BOARDS_PATH):
        return None
    try:
        with open(_DEFAULT_BOARDS_PATH, encoding="utf-8") as f:
            return json.load(f)
    except Exception as e:
        logger.warning(f"自选板块读取失败: {e}")
        return None


def refresh_board_names(cfg: Optional[Dict] = None) -> Dict:
    """仅刷新板块展示名（重读 blocknew.cfg/blockname.txt），不动 watchlist 成员。

    用于两类场景，且都无需整体重同步（整体重同步会改写 watchlist）：
    1. 通达信改了板块中文名；
    2. W42.3 名称解析升级（改读 blocknew.cfg）后，让已同步的 tdx_boards.json
       立即生效。

    行为：
    - 按各 .blk 文件重推导展示名，重建 tdx_boards.json 的板块名→成分股
      （同名板块合并 codes）；保留 codes/file/selected/synced_at 等元信息；
    - 同步把 watchlist 中 source=tdx_local 条目的 board 字符串重命名
      （仅改名，不增删任何股票）。
    未同步过时返回 {ok:False}（先 sync-boards）。
    """
    snap = load_tdx_boards()
    if not snap or not snap.get("boards"):
        return {"ok": False, "reason": "尚未同步过板块（先 sync-boards）",
                "refreshed": 0}
    from ..adapters.tdx_local import _board_name_of, reload_board_overrides
    reload_board_overrides()  # 外部覆盖映射可能已更新，先清缓存

    # 1) 按文件重推导展示名，重建 boards（同名合并 codes）
    new_boards: Dict[str, Dict] = {}
    rename: Dict[str, str] = {}  # 旧名 → 新名
    for old_name, b in snap["boards"].items():
        fp = b.get("file", "")
        new_name = _board_name_of(fp) if fp else old_name
        rename[old_name] = new_name
        if new_name in new_boards:
            new_boards[new_name]["codes"] = sorted(
                set(new_boards[new_name]["codes"]) | set(b.get("codes", [])))
        else:
            new_boards[new_name] = {"file": fp,
                                    "codes": list(b.get("codes", []))}
    snap["boards"] = new_boards
    snap["refreshed_at"] = _today()
    os.makedirs(os.path.dirname(_DEFAULT_BOARDS_PATH), exist_ok=True)
    with open(_DEFAULT_BOARDS_PATH, "w", encoding="utf-8") as f:
        json.dump(snap, f, ensure_ascii=False, indent=1)

    # 2) 同步重命名 watchlist 中 tdx_local 条目的 board 字符串（纯改名）
    items = _load_items()
    renamed = 0
    for it in items:
        if it.get("source") != "tdx_local":
            continue
        boards = it.get("board") or []
        new_list = [rename.get(x, x) for x in boards]
        if new_list != boards:
            it["board"] = new_list
            renamed += 1
    if renamed:
        _write_items(items)

    return {"ok": True, "refreshed": len(new_boards),
            "renamed_watchlist": renamed, "refreshed_at": snap["refreshed_at"]}


def list_tdx_boards() -> List[str]:
    """已同步的板块名列表（顺序与文件一致）。"""
    b = load_tdx_boards()
    return list(b.get("boards", {}).keys()) if b else []


def codes_of_board(name: str, boards: Optional[Dict] = None) -> List[str]:
    """板块名 → 成分股代码列表（未同步/不存在返回空）。"""
    b = boards or load_tdx_boards()
    if not b:
        return []
    blk = b.get("boards", {}).get(name)
    return list(blk.get("codes", [])) if blk else []


def boards_of_symbol(symbol: str, boards: Optional[Dict] = None) -> List[str]:
    """代码 → 所属板块名列表（未同步/无归属返回空）。"""
    b = boards or load_tdx_boards()
    if not b:
        return []
    return [name for name, blk in b.get("boards", {}).items()
            if symbol in blk.get("codes", [])]


def tdx_boards_summary() -> Dict:
    """板块快照概要（Web 状态/日志用）。"""
    b = load_tdx_boards()
    if not b:
        return {"synced": False}
    return {"synced": True, "synced_at": b.get("synced_at"),
            "source_dir": b.get("source_dir"),
            "n_boards": len(b.get("boards", {})),
            "boards": {name: len(blk.get("codes", []))
                       for name, blk in b.get("boards", {}).items()}}


def search_stock(keyword: str, limit: int = 10, cfg: Optional[Dict] = None) -> List[Dict]:
    """按代码或名称搜索股票：[{code, name}]。

    code 输出 sh600519 格式（可直接用于分析）；keyword 为空/纯代码 → 精确/前缀匹配，
    否则按名称包含匹配（支持中文/拼音片段）。
    """
    kw = str(keyword or '').strip()
    if not kw:
        return []
    from ..adapters.market import MarketDataClient

    svc = MarketDataClient(cfg or {})
    stocks = svc.fetch_stock_list()  # [{code, name}]
    out: List[Dict] = []
    try:
        norm = normalize_symbol(kw)  # 合法代码 → 精确匹配优先
        digits = norm.split('.')[0]
    except Exception:
        digits = ''.join(ch for ch in kw if ch.isdigit()) or None

    for s in stocks:
        code = str(s.get('code', ''))
        name = str(s.get('name', ''))
        if digits and digits in code:
            out.append({'code': code, 'name': name})
        elif kw.lower() in name.lower():
            out.append({'code': code, 'name': name})
        if len(out) >= limit:
            break
    return out


# ---------------- 自选股导入/导出（W112 + W113） ----------------
def export_watchlist(fmt: str = "json") -> str:
    """导出自选股为文本。

    fmt=json：完整对象列表（symbol/name/source/source_file/board/added_at/held/priority），
        与 data/watchlist.json 同构，可直接用于跨服务器同步（无损）。
    fmt=csv ：列 代码,名称,来源,来源文件,板块,持仓,优先级,加入日期；Excel 可直接打开。
    fmt=txt ：每行一个代码（600519.SH），最简格式。
    fmt=ths ：同花顺可导入格式（每行「代码 名称」）。
    fmt=tdx ：通达信可导入格式（每行首位市场标志+6位代码：1沪/0深/2北）。
    """
    items = _load_items()
    fmt = (fmt or "json").lower()
    if fmt in ("json", "jsonl"):
        return json.dumps(items, ensure_ascii=False, indent=1)
    if fmt == "csv":
        import csv
        import io
        buf = io.StringIO()
        w = csv.writer(buf)
        w.writerow(["代码", "名称", "来源", "来源文件", "板块", "持仓", "优先级", "加入日期"])
        for it in items:
            w.writerow([it["symbol"], it.get("name", ""), it.get("source", ""),
                        it.get("source_file", ""), "|".join(it.get("board", []) or []),
                        "是" if it.get("held") else "", it.get("priority", DEFAULT_PRIORITY),
                        it.get("added_at", "")])
        return buf.getvalue()
    if fmt in ("txt", "codes"):
        return "\n".join(it["symbol"] for it in items) + ("\n" if items else "")
    if fmt == "ths":
        # 同花顺导入：每行「代码 名称」，代码用纯6位（同花顺按交易所述推断）
        lines = []
        for it in items:
            digits = it["symbol"].split(".")[0]
            nm = (it.get("name") or "").strip()
            lines.append(f"{digits} {nm}".rstrip())
        return "\n".join(lines) + ("\n" if lines else "")
    if fmt == "tdx":
        # 通达信 zxg.blk：首位 1=沪/0=深/2=北 + 6位代码
        exch_map = {"SH": "1", "SZ": "0", "BJ": "2"}
        lines = []
        for it in items:
            digits, _, exch = it["symbol"].partition(".")
            lines.append(exch_map.get(exch.upper(), "1") + digits)
        return "\n".join(lines) + ("\n" if lines else "")
    raise ValueError(f"不支持的导出格式: {fmt}（可选 json/csv/txt/ths/tdx）")


def import_watchlist(text: str, fmt: str = "auto", mode: str = "merge") -> Dict:
    """从文本导入自选股（去重合并 / 覆盖）。

    :param text: 文件内容（JSON 数组 / CSV / 每行一个代码 / 券商格式）
    :param fmt: auto|json|csv|txt|ths|tdx。auto 自动识别；ths/tdx 为同花顺/通达信
        导出格式（券商格式一律按 manual 来源导入，不覆盖已有 held 持仓标记）。
    :param mode: merge（默认，合并不覆盖已有）| replace（整体覆盖）
    :return: {added, skipped, total, mode, fmt, symbols:[新增代码]}
    """
    text = (text or "").strip()
    if not text:
        return {"added": 0, "skipped": 0, "total": 0, "mode": mode,
                "fmt": fmt, "symbols": []}
    fmt = (fmt or "auto").lower()
    if fmt == "auto":
        if text[0] in "[{":
            fmt = "json"
        elif "\n" not in text and "," in text and not text.split(",")[0].strip().replace(".", "").isdigit():
            fmt = "csv"
        else:
            fmt = "txt"  # 券商纯代码文本也走 txt（normalize_symbol 能识别 600519 等）

    incoming: List[Dict] = []
    if fmt in ("ths", "tdx"):
        incoming = _parse_broker_codes(text, fmt)
    elif fmt == "json":
        raw = json.loads(text)
        if isinstance(raw, dict):
            raw = raw.get("items") or raw.get("watchlist") or []
        if not isinstance(raw, list):
            raise ValueError("JSON 导入需为对象数组")
        for it in raw:
            if isinstance(it, str):
                incoming.append({"symbol": it, "name": "", "source": "manual"})
            elif isinstance(it, dict):
                norm = _normalize_item(it)
                if norm:
                    incoming.append(norm)
    elif fmt == "csv":
        import csv
        import io
        reader = csv.reader(io.StringIO(text))
        rows = list(reader)
        header = [c.strip() for c in rows[0]] if rows else []
        if header and not _looks_like_code(header[0]):
            idx_code = next((i for i, c in enumerate(header) if c in ("代码", "code", "symbol")), 0)
            idx_name = next((i for i, c in enumerate(header) if c in ("名称", "name")), None)
            idx_src = next((i for i, c in enumerate(header) if c in ("来源", "source")), None)
            idx_board = next((i for i, c in enumerate(header) if c in ("板块", "board")), None)
            idx_held = next((i for i, c in enumerate(header) if c in ("持仓", "held")), None)
            idx_pri = next((i for i, c in enumerate(header) if c in ("优先级", "priority", "级别")), None)
            for r in rows[1:]:
                if not r or not r[idx_code].strip():
                    continue
                d = {"symbol": r[idx_code].strip(),
                     "name": r[idx_name].strip() if idx_name is not None and idx_name < len(r) else "",
                     "source": r[idx_src].strip() if idx_src is not None and idx_src < len(r) else "manual",
                     "board": [b for b in r[idx_board].split("|") if b] if idx_board is not None and idx_board < len(r) else []}
                if idx_held is not None and idx_held < len(r):
                    d["held"] = r[idx_held].strip() in ("是", "1", "true", "True", "Y", "y")
                if idx_pri is not None and idx_pri < len(r):
                    d["priority"] = r[idx_pri].strip()
                incoming.append(d)
        else:
            for r in rows:
                if r and r[0].strip():
                    incoming.append({"symbol": r[0].strip(),
                                     "name": r[1].strip() if len(r) > 1 else "",
                                     "source": "manual"})
    else:  # txt：每行/空白分隔的代码
        import re
        tokens = re.split(r"[\s,;]+", text)
        incoming = [{"symbol": t, "name": "", "source": "manual"}
                    for t in tokens if t.strip()]

    # 规范化 + 去重（保留首次）
    seen: set = set()
    norm_in: List[Dict] = []
    for d in incoming:
        try:
            sym = normalize_symbol(str(d.get("symbol", "")))
        except Exception:
            continue
        if not sym or sym in seen:
            continue
        seen.add(sym)
        src = d.get("source") if d.get("source") in _SOURCES else "manual"
        norm_in.append({"symbol": sym, "name": str(d.get("name") or ""),
                        "source": src, "source_file": str(d.get("source_file") or ""),
                        "board": d.get("board") if isinstance(d.get("board"), list) else [],
                        "added_at": str(d.get("added_at") or _today()),
                        "held": bool(d.get("held", False)),
                        "priority": _norm_priority(d.get("priority"))})

    before = _load_items()
    if mode == "replace":
        final = norm_in
        added_syms = [d["symbol"] for d in norm_in]
    else:  # merge：已有保留（含已有 held），只加新的
        have = {it["symbol"] for it in before}
        added_items = [d for d in norm_in if d["symbol"] not in have]
        final = before + added_items
        added_syms = [d["symbol"] for d in added_items]
    _write_items(final)
    return {"added": len(added_syms),
            "skipped": len(seen) - len(added_syms),
            "total": len(final), "mode": mode, "fmt": fmt,
            "symbols": added_syms}


# ---------------- W113：持仓股标记 API ----------------
def set_held(symbol: str, held: bool = True) -> List[Dict]:
    """标记/取消某只自选为持仓股；不在自选里则自动加入。返回最新条目列表。"""
    sym = normalize_symbol(str(symbol))
    items = _load_items()
    for it in items:
        if it["symbol"] == sym:
            it["held"] = bool(held)
            break
    else:
        items.append({"symbol": sym, "name": "", "source": "manual",
                      "source_file": "", "board": [], "added_at": _today(),
                      "held": bool(held), "priority": DEFAULT_PRIORITY})
    _write_items(items)
    return items


def set_held_many(symbols: List[str], held: bool = True) -> int:
    """批量标记持仓（用于导入持仓清单）。返回变更只数。"""
    n = 0
    targets = set()
    for c in symbols:
        try:
            targets.add(normalize_symbol(str(c)))
        except Exception:
            continue
    items = _load_items()
    have = {it["symbol"] for it in items}
    for it in items:
        if it["symbol"] in targets and it.get("held") != bool(held):
            it["held"] = bool(held)
            n += 1
    for sym in targets - have:
        items.append({"symbol": sym, "name": "", "source": "manual",
                      "source_file": "", "board": [], "added_at": _today(),
                      "held": bool(held), "priority": DEFAULT_PRIORITY})
        n += 1
    if n:
        _write_items(items)
    return n


def is_held(symbol: str) -> bool:
    try:
        sym = normalize_symbol(str(symbol))
    except Exception:
        return False
    return any(it["symbol"] == sym and it.get("held") for it in _load_items())


def held_codes() -> List[str]:
    """返回持仓股代码列表（600519.SH 格式）。"""
    return [it["symbol"] for it in _load_items() if it.get("held")]


def load_held_map() -> Dict[str, bool]:
    """返回 {code: held}，供通知分组使用（一次读盘）。"""
    return {it["symbol"]: bool(it.get("held")) for it in _load_items()}


# ---------------- W192：自选股分级 API（持仓 / 优先级1-3 / 默认9） ----------------
def set_priority(symbol: str, priority: int) -> List[Dict]:
    """设置某只自选股的优先级（1/2/3/9，其余回退 9）；不在自选里则自动加入。
    返回最新条目列表。持仓股的 priority 字段也会更新，但通知分档以持仓为准。
    """
    sym = normalize_symbol(str(symbol))
    p = _norm_priority(priority)
    items = _load_items()
    for it in items:
        if it["symbol"] == sym:
            it["priority"] = p
            break
    else:
        items.append({"symbol": sym, "name": "", "source": "manual",
                      "source_file": "", "board": [], "added_at": _today(),
                      "held": False, "priority": p})
    _write_items(items)
    return items


def set_priority_many(symbols: List[str], priority: int) -> int:
    """批量设置优先级。返回变更只数。"""
    p = _norm_priority(priority)
    targets = set()
    for c in symbols:
        try:
            targets.add(normalize_symbol(str(c)))
        except Exception:
            continue
    items = _load_items()
    have = {it["symbol"] for it in items}
    n = 0
    for it in items:
        if it["symbol"] in targets and it.get("priority", DEFAULT_PRIORITY) != p:
            it["priority"] = p
            n += 1
    for sym in sorted(targets - have):
        items.append({"symbol": sym, "name": "", "source": "manual",
                      "source_file": "", "board": [], "added_at": _today(),
                      "held": False, "priority": p})
        n += 1
    if n:
        _write_items(items)
    return n


def load_priority_map() -> Dict[str, int]:
    """返回 {code: priority}，供通知分组使用（一次读盘）。"""
    return {it["symbol"]: _norm_priority(it.get("priority"))
            for it in _load_items()}


def priority_of(symbol: str) -> int:
    """返回某只自选股的优先级（不在自选返回 9）。"""
    try:
        sym = normalize_symbol(str(symbol))
    except Exception:
        return DEFAULT_PRIORITY
    for it in _load_items():
        if it["symbol"] == sym:
            return _norm_priority(it.get("priority"))
    return DEFAULT_PRIORITY


def tier_of(held: bool, priority: int) -> str:
    """把 held + priority 折算为通知分档 key：held / P1 / P2 / P3 / P9。

    持仓永远最高挡（held），priority 仅对非持仓股生效。
    """
    if held:
        return "held"
    return {1: "P1", 2: "P2", 3: "P3"}.get(_norm_priority(priority), "P9")


# ---------------- W113：券商格式解析（同花顺 / 通达信） ----------------
def _parse_broker_codes(text: str, fmt: str) -> List[Dict]:
    """解析同花顺/通达信导出的自选文本 → [{symbol,name,source}]（W113）。

    ths（同花顺）：常见每行「600519」「600519.SH」「sh600519」「贵州茅台 600519」
        「600519 贵州茅台」，也可能带表头/逗号/BOM。策略：逐 token 用正则抓 6 位
        代码并交给 normalize_symbol 推断市场，名称取同一行里的中文串。
    tdx（通达信）：每行首位市场标志 + 6 位（1=沪/0=深/2=北，如 1600519），
        兼容纯 6 位、带引号、制表符、GBK 解码后的文本。
    """
    import re
    out: List[Dict] = []
    seen: set = set()

    def add(code: str, name: str = ""):
        try:
            sym = normalize_symbol(str(code).strip())
        except Exception:
            return
        if sym in seen:
            return
        seen.add(sym)
        out.append({"symbol": sym, "name": (name or "").strip(), "source": "manual"})

    if fmt == "tdx":
        for line in text.splitlines():
            token = line.strip().strip('"').strip("'").strip()
            if not token:
                continue
            # 优先 7 位市场标志格式
            m7 = re.match(r"^([012])(\d{6})", token)
            if m7:
                exch = {"1": "SH", "0": "SZ", "2": "BJ"}[m7.group(1)]
                add(m7.group(2) + "." + exch)
                continue
            # 逐行抓第一个 6 位代码
            m6 = re.search(r"(\d{6})", token)
            if m6:
                add(m6.group(1))
    else:  # ths
        for line in text.splitlines():
            token = line.strip().lstrip("\ufeff").strip()
            if not token:
                continue
            # 抓代码（支持 600519 / 600519.SH / sh600519）
            m = re.search(r"(?:(sh|sz|bj)[.]?)?(\d{6})(?:[.](SH|SZ|BJ))?", token, re.I)
            if not m:
                continue
            prefix, digits, suffix = m.group(1), m.group(2), m.group(3)
            code = digits
            if suffix:
                code = digits + "." + suffix.upper()
            elif prefix:
                code = digits + "." + prefix.upper()
            # 名称：整行去掉代码 token 与常见分隔符后剩下的中文/字母
            rest = token.replace(m.group(0), " ")
            name = re.sub(r"[\s,，\t|]+", " ", rest).strip()
            name = re.sub(r"^[\d.]+", "", name).strip()
            add(code, name)
    return out


def _looks_like_code(s: str) -> bool:
    """判断是否像股票代码（600519.SH / sh600519 / 600519）。"""
    import re
    return bool(re.match(r"^\s*(sh|sz)?\d{6}(\.(SH|SZ))?\s*$", s, re.I))

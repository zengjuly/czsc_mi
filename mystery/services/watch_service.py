"""mystery.services.watch_service — 定制观测的编排服务（W156）。

职责：
1. list_rules_with_status(db) —— 后台表格数据源：规则 + 最新命中状态/理由。
2. evaluate_all(db, symbols=None, notify=True) —— 后台分析任务调用：
   遍历启用规则 → 取对应 period K 线 → evaluate_rule → 汇总表格行；
   命中且（今日未通知过或首次）时经 feishu.send_text 通知（含条件与理由）。
3. 通知去重：用 watch_rule.last_hit_date 记录最近命中日；同一自然日首次命中才发，
   避免每次扫描刷屏。规则 reason（观测理由）随通知一起发出。

DB 依赖只在此模块，engine 保持纯函数。
"""
from __future__ import annotations

from datetime import date
import logging
from typing import Any, Dict, List, Optional

import pandas as pd

from ..adapters import codes as _codes
from . import feishu
from .watch_engine import evaluate_rule

logger = logging.getLogger(__name__)

_VALID_PERIODS = ("daily", "weekly", "30m", "60m")


def _minute_df(db, symbol: str, period: str):
    """W160：从分钟K线表 stock_kline_min30 读取 30m/60m，返回英文列 DataFrame。

    分钟K线与日线不同库表：code 用内部格式（600150.SH）、列名为 dt，
    而 db.load_kline 只查 stock_kline_data（code 为 sh.600150、列名为 date）。
    直接用当前 db 的连接读，既不引入 Min30Repo 建表副作用，也保证多实例库一致。
    """
    conn = db._connect()
    try:
        rows = conn.execute(
            "SELECT dt, close FROM stock_kline_min30 "
            "WHERE code=? AND period=? ORDER BY dt", (symbol, period)).fetchall()
    finally:
        conn.close()
    if not rows:
        return None
    return pd.DataFrame({"date": [r[0] for r in rows],
                         "close": [r[1] for r in rows]})


def _weekly_from_daily(daily):
    """W160：weekly 表缺该票时，由日 K 按自然周重采样出 MA5周样本。"""
    if daily is None or len(daily) == 0 or "date" not in daily.columns:
        return None
    try:
        d = daily.copy()
        d["date"] = pd.to_datetime(d["date"])
        d = d.set_index("date").sort_index()
        w = d["close"].resample("W-FRI").last().dropna()
        return pd.DataFrame({"date": [x.strftime("%Y-%m-%d") for x in w.index],
                             "close": w.tolist()})
    except Exception as e:  # noqa: BLE001
        logger.warning(f"[watch] 周线重采样失败: {str(e)[:80]}")
        return None


def _bars(db, symbol: str, period: str):
    """W160：按周期正确取数（修正原实现直接用原始 symbol 查库导致恒空）。

    - daily/weekly：stock_kline_data 的 code 为 ``sh.600150``（db_code_of 格式），
      原始规则 symbol 为 ``600150.SH`` / ``sh600150``，必须归一化再查。
    - 30m/60m：数据在 stock_kline_min30 表，需走 Min30Repo（内部 code 格式）。
    - weekly 缺该票时由 daily 重采样兜底，避免"无K线"误报。
    """
    if period not in _VALID_PERIODS:
        return None
    try:
        internal = _codes.normalize_symbol(symbol)  # 600150.SH / sh600150 → 600150.SH
        if period in ("30m", "60m"):
            return _minute_df(db, internal, period)
        db_code = _codes.db_code_of(symbol)  # → sh.600150
        df = db.load_kline(db_code, period=period)
        if period == "weekly" and (df is None or len(df) == 0):
            # 日线重采样兜底：部分票无独立 weekly 表记录
            daily = db.load_kline(db_code, period="daily")
            df = _weekly_from_daily(daily)
        return df
    except Exception as e:
        logger.warning(f"[watch] 取K线失败 {symbol}/{period}: {str(e)[:80]}")
        return None


# W226：动态标的标记——「对所有自选股生效」「按子目录生效」。
# 原版 W176 的「选择全部自选股」是静态展开（勾选时把当时自选股全量写入 targets），
# 之后新增自选股不生效；动态标记只存一条记录，评估时实时解析当前自选股/子目录成分。
# 解析统一收敛在 _target_records，使原版网页手动检测、后台定时任务、Rust 桥接
# check 三条路径口径完全一致（口径零偏差）。
DYN_ALL_SYMBOL = 'ALL_WATCHLIST'
DYN_BOARD_SYMBOL = 'BOARD_DIR'


def _watch_items() -> List[Dict]:
    try:
        from . import watchlist as _wl
        return list(_wl.load_watchlist_items() or [])
    except Exception:
        return []


def _board_symbols(board_name: str) -> List[str]:
    """子目录成分股：优先 tdx_boards 快照；无快照时从 watchlist 条目的 board 字段反查。"""
    if not board_name:
        return []
    try:
        from . import watchlist as _wl
        syms = [str(x) for x in (_wl.codes_of_board(board_name) or []) if x]
        if syms:
            return syms
        # W226 兜底：未同步 tdx_boards.json 时，直接从自选股 board 字段反查
        for it in _watch_items():
            if board_name in (it.get("board") or []):
                syms.append(str(it.get("symbol") or ""))
        return [s for s in syms if s]
    except Exception:
        return []


def _target_records(db, rule: Dict) -> List[Dict]:
    """规则标的完整记录，动态标记实时展开为当前自选股/子目录成分（W226）。

    - sec_type='all'（symbol=ALL_WATCHLIST）：全部自选股，每次评估实时读取；
    - sec_type='board'（symbol=BOARD_DIR*，name=板块名）：该子目录当前成分股；
    - 其余按静态 target 处理；兼容旧规则（无 target 行）用 symbol 兜底。
    """
    try:
        raw = list(rule.get('targets') or [])
    except Exception:
        raw = []
    if not raw and rule.get('symbol') and rule.get('symbol') != 'MULTI':
        raw = [{'symbol': rule['symbol'], 'name': '', 'sec_type': 'stock'}]
    items_cache = None
    out: List[Dict] = []
    seen = set()
    for t in raw:
        sym = str(t.get('symbol') or '').strip()
        sec = str(t.get('sec_type') or 'stock')
        if not sym:
            continue
        if sec == 'all' or sym == DYN_ALL_SYMBOL:
            if items_cache is None:
                items_cache = _watch_items()
            for it in items_cache:
                s = str(it.get('symbol') or '').strip()
                if s and s not in seen:
                    seen.add(s)
                    out.append({'symbol': s, 'name': str(it.get('name') or ''),
                                'sec_type': 'stock'})
        elif sec == 'board' or sym.startswith(DYN_BOARD_SYMBOL):
            for s in _board_symbols(str(t.get('name') or '')):
                if s not in seen:
                    seen.add(s)
                    out.append({'symbol': s, 'name': '', 'sec_type': 'stock'})
        elif sym != 'MULTI' and sym not in seen:
            seen.add(sym)
            out.append(t)
    return out


def _target_symbols(db, rule: Dict) -> List[str]:
    """W176/W226：规则的全部标的 symbol；动态标记实时展开（口径零偏差）。"""
    return [t['symbol'] for t in _target_records(db, rule)]


def evaluate_all(db, symbols: Optional[List[str]] = None,
                 notify: bool = True, *, today: Optional[str] = None,
                 periods: Optional[List[str]] = None) -> Dict[str, Any]:
    """评估全部启用规则，返回 {rows, notified}。

    rows: 汇总表格行（dict），字段：symbol/name/logic/条件摘要/状态/观测理由/最近命中。
    notified: 本次发出的飞书通知条数。

    W164 周期分频：``periods`` 指定本次只评估"含这些周期条件"的规则，并且
    只取这些周期的条件参与命中判断（避免用未收完的其它周期半成品 K 误报）。
    为兼容 AND 语义：若规则为 AND 且其条件跨多个周期，而本次 periods 未
    覆盖全部所需周期，则本规则本次跳过（等该周期 K 完整的心跳再评估）；
    OR 规则只要有一个本次周期条件命中即可通知。periods=None 时保持原行为
    （评估全部条件），供后台全量扫描/手动检测使用。
    """
    today = today or date.today().isoformat()
    rules = db.list_rules(enabled_only=True)
    if symbols:
        symset = set(symbols)
        # W176: 多标的——规则的任一 target 命中即纳入
        rules = [r for r in rules
                 if r.get("symbol") in symset
                 or bool(symset & set(_target_symbols(db, r)))]
    pset = set(periods) if periods else None
    rows: List[Dict[str, Any]] = []
    notified = 0
    for rule in rules:
        conds = rule.get("conditions") or []
        if pset is not None:
            rule_periods = {str(c.get("period", "daily")) for c in conds}
            due_conds = [c for c in conds if str(c.get("period", "daily")) in pset]
            if not due_conds:
                continue  # 本规则不含本次要检测的周期
            logic = str(rule.get("logic", "AND")).upper()
            if logic != "OR" and not rule_periods.issubset(pset):
                continue  # AND 规则需全部周期齐备才评估，避免半成品误判
            conds = due_conds
        eval_rule = rule
        if pset is not None:
            eval_rule = dict(rule)
            eval_rule["conditions"] = conds
        # W176: 逐标的评估
        targets = _target_symbols(db, rule)
        if symbols:
            targets = [t for t in targets if t in set(symbols)] or targets
        name_map = {t.get('symbol'): t.get('name', '')
                    for t in _target_records(db, rule)}
        hit_symbols = []
        for sym in targets:
            bp = {}
            for c in conds:
                p = str(c.get("period", "daily"))
                if p not in bp:
                    bp[p] = _bars(db, sym, p)
            one = dict(eval_rule)
            one["symbol"] = sym
            res = evaluate_rule(one, bp)
            hit = bool(res["hit"])
            _nm = name_map.get(sym) or rule.get('name', '')
            rows.append({
                "id": rule["id"],
                "symbol": sym,
                "name": _nm,
                "logic": rule["logic"],
                "hit": hit,
                "status": "✅ 成立" if hit else "— 未成立",
                "条件": res["summary"],
                "观测理由": rule.get("reason", ""),
                "最近命中": rule.get("last_hit_date", "") or "—",
            })
            if hit:
                hit_symbols.append(f"{sym} {_nm}".strip())
        if hit_symbols:
            # 规则级去重：当天首次命中才发（多标的合并一条通知，避免刷屏）
            first_of_day = (rule.get("last_hit_date") or "") != today
            db.mark_rule_hit(rule["id"], today)
            if notify and rule.get("notify") and first_of_day:
                period_tag = ""
                if pset is not None:
                    hit_periods = sorted({str(c.get("period", "daily")) for c in conds})
                    period_tag = f"触发周期：{'/'.join(hit_periods)}\n"
                _summary = rows[-len(targets)]["条件"] if targets else ""
                text = (f"📌 观测条件成立｜{rule['name'] or rule['id']}\n"
                        f"命中标的（{len(hit_symbols)}）：{'；'.join(hit_symbols)}\n"
                        f"{period_tag}条件（{rule['logic']}）：{_summary}\n"
                        f"观测理由：{rule.get('reason') or '（未填写）'}")
                if feishu.send_text(text, prefix="观测提醒 ", channel="watch"):
                    notified += 1
                else:
                    logger.warning(f"[watch] 飞书通知发送失败 rule={rule['id']}")
    return {"rows": rows, "notified": notified}


def list_rules_with_status(db) -> List[Dict[str, Any]]:
    """后台表格：列出全部规则（含停用）+ 当前状态（不重算指标，展示最近命中）。"""
    out = []
    for r in db.list_rules():
        cond_summary = "; ".join(
            f"{c['metric']}/{c['period']}/{c['op']}" + (f"(n={c['n']})" if c.get("n") else "")
            for c in r.get("conditions") or [])
        out.append({
            "id": r["id"],
            "symbol": r["symbol"],
            "name": r["name"],
            "logic": r["logic"],
            "enabled": "启用" if r.get("enabled") else "停用",
            "notify": "开" if r.get("notify") else "关",
            "条件": cond_summary,
            "观测理由": r.get("reason", ""),
            "最近命中": r.get("last_hit_date") or "—",
            "命中次数": r.get("hit_count", 0),
        })
    return out

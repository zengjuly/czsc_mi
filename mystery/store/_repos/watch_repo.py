"""mystery.store._repos.watch_repo - 个股评论 + 定制观测条件的 Repo Mixin（W156）。

评论：stock_comment(symbol, content, created_at, updated_at)。
观测：watch_rule（组：symbol/logic/reason/enabled/notify）+ watch_condition（子条件：metric/period/n/op/threshold/note）。
全部操作走 self._lock + 短连接，与其余 Repo 一致；方法名统一 add_/list_/update_/delete_。
"""
from __future__ import annotations

from datetime import datetime
from typing import Any, Dict, List, Optional


def _now() -> str:
    return datetime.now().strftime("%Y-%m-%d %H:%M:%S")


class WatchRepoMixin:
    """评论与观测条件的 CRUD（挂到 MysteryDB 上）。"""

    # ---------- 个股评论 ----------
    def add_comment(self, symbol: str, content: str) -> int:
        with self._lock:
            conn = self._connect()
            try:
                cur = conn.execute(
                    "INSERT INTO stock_comment(symbol,content,created_at,updated_at) VALUES(?,?,?,?)",
                    (symbol, content, _now(), _now()))
                conn.commit()
                return int(cur.lastrowid)
            finally:
                conn.close()

    def list_comments(self, symbol: str) -> List[Dict[str, Any]]:
        with self._lock:
            conn = self._connect()
            try:
                rows = conn.execute(
                    "SELECT id,symbol,content,created_at,updated_at FROM stock_comment "
                    "WHERE symbol=? ORDER BY id DESC", (symbol,)).fetchall()
                return [{"id": r[0], "symbol": r[1], "content": r[2],
                         "created_at": r[3], "updated_at": r[4]} for r in rows]
            finally:
                conn.close()

    def update_comment(self, comment_id: int, content: str) -> bool:
        with self._lock:
            conn = self._connect()
            try:
                cur = conn.execute(
                    "UPDATE stock_comment SET content=?,updated_at=? WHERE id=?",
                    (content, _now(), int(comment_id)))
                conn.commit()
                return cur.rowcount > 0
            finally:
                conn.close()

    def delete_comment(self, comment_id: int) -> bool:
        with self._lock:
            conn = self._connect()
            try:
                cur = conn.execute("DELETE FROM stock_comment WHERE id=?", (int(comment_id),))
                conn.commit()
                return cur.rowcount > 0
            finally:
                conn.close()

    # ---------- 观测规则 ----------
    @staticmethod
    def _normalize_cond(c: Dict) -> Dict:
        return {
            "metric": str(c.get("metric", "ma")),
            "period": str(c.get("period", "daily")),
            "n": int(c.get("n", 0) or 0),
            "op": str(c.get("op", "above")),
            "threshold": (float(c["threshold"]) if c.get("threshold") not in (None, "") else None),
            "note": str(c.get("note", "") or ""),
        }

    def add_rule(self, symbol: str, name: str, logic: str, reason: str,
                 enabled: bool, notify: bool, conditions: List[Dict]) -> int:
        with self._lock:
            conn = self._connect()
            try:
                cur = conn.execute(
                    "INSERT INTO watch_rule(symbol,name,logic,reason,enabled,notify,created_at,updated_at) "
                    "VALUES(?,?,?,?,?,?,?,?)",
                    (symbol, name, logic.upper() if logic.upper() in ("AND", "OR") else "AND",
                     reason, 1 if enabled else 0, 1 if notify else 0, _now(), _now()))
                rid = int(cur.lastrowid)
                for i, c in enumerate(conditions):
                    nc = self._normalize_cond(c)
                    conn.execute(
                        "INSERT INTO watch_condition(rule_id,metric,period,n,op,threshold,note,sort_no) "
                        "VALUES(?,?,?,?,?,?,?,?)",
                        (rid, nc["metric"], nc["period"], nc["n"], nc["op"],
                         nc["threshold"], nc["note"], i))
                conn.commit()
                return rid
            finally:
                conn.close()

    def update_rule(self, rule_id: int, **fields) -> bool:
        allowed = {"symbol", "name", "logic", "reason", "enabled", "notify"}
        sets, params = [], []
        for k, v in fields.items():
            if k in allowed:
                if k == "logic":
                    v = v.upper() if str(v).upper() in ("AND", "OR") else "AND"
                if k in ("enabled", "notify"):
                    v = 1 if v else 0
                sets.append(f"{k}=?")
                params.append(v)
        with self._lock:
            conn = self._connect()
            try:
                if sets:
                    sets.append("updated_at=?")
                    params.append(_now())
                    params.append(int(rule_id))
                    conn.execute(f"UPDATE watch_rule SET {','.join(sets)} WHERE id=?", tuple(params))
                if "conditions" in fields:
                    conn.execute("DELETE FROM watch_condition WHERE rule_id=?", (int(rule_id),))
                    for i, c in enumerate(fields["conditions"] or []):
                        nc = self._normalize_cond(c)
                        conn.execute(
                            "INSERT INTO watch_condition(rule_id,metric,period,n,op,threshold,note,sort_no) "
                            "VALUES(?,?,?,?,?,?,?,?)",
                            (int(rule_id), nc["metric"], nc["period"], nc["n"], nc["op"],
                             nc["threshold"], nc["note"], i))
                    conn.execute("UPDATE watch_rule SET updated_at=? WHERE id=?", (_now(), int(rule_id)))
                conn.commit()
                return True
            finally:
                conn.close()

    def delete_rule(self, rule_id: int) -> bool:
        with self._lock:
            conn = self._connect()
            try:
                conn.execute("DELETE FROM watch_condition WHERE rule_id=?", (int(rule_id),))
                cur = conn.execute("DELETE FROM watch_rule WHERE id=?", (int(rule_id),))
                conn.commit()
                return cur.rowcount > 0
            finally:
                conn.close()

    def list_rules(self, symbol: Optional[str] = None, enabled_only: bool = False) -> List[Dict[str, Any]]:
        with self._lock:
            conn = self._connect()
            try:
                sql = ("SELECT id,symbol,name,logic,reason,enabled,notify,last_hit_date,hit_count,"
                       "created_at,updated_at FROM watch_rule WHERE 1=1")
                params: List[Any] = []
                if symbol:
                    sql += " AND symbol=?"
                    params.append(symbol)
                if enabled_only:
                    sql += " AND enabled=1"
                sql += " ORDER BY id DESC"
                _RULE_COLS = ("id", "symbol", "name", "logic", "reason", "enabled",
                              "notify", "last_hit_date", "hit_count", "created_at", "updated_at")
                rules = [dict(zip(_RULE_COLS, r)) for r in conn.execute(sql, tuple(params)).fetchall()]
                for r in rules:
                    _C_COLS = ("id", "metric", "period", "n", "op", "threshold", "note")
                    r["conditions"] = [dict(zip(_C_COLS, c)) for c in conn.execute(
                        "SELECT id,metric,period,n,op,threshold,note FROM watch_condition "
                        "WHERE rule_id=? ORDER BY sort_no,id", (r["id"],)).fetchall()]
                return rules
            finally:
                conn.close()

    def mark_rule_hit(self, rule_id: int, hit_date: str) -> None:
        with self._lock:
            conn = self._connect()
            try:
                conn.execute(
                    "UPDATE watch_rule SET last_hit_date=?,hit_count=hit_count+1,updated_at=? WHERE id=?",
                    (hit_date, _now(), int(rule_id)))
                conn.commit()
            finally:
                conn.close()

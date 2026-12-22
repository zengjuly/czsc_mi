#!/usr/bin/env python3
"""自选指数日K同步（W586，外部数据源保留 Python）。

从 tdx-web /api/index/all 拉自选里「走 stock_kline_data 的指数」（399xxx.SZ /
000xxx.SH 等）日K，价格/1000、volume×100、amount/1000 还原，按
(code,date,period) 幂等 upsert 进 stock_kline_data，并补一条 stock_industry_info
名称记录。

背景：板块（tdx_880xxx）日K走 sector_kline，由 docs/sync_industry_kline.py（tdx-api 通达信源）同步；
宽基8只走 sync-major-indexes（fuyao）。唯独自选里的非宽基指数（如 399967.SZ
中证军工）三条链路都不覆盖，行情永久停在首次入库日。本脚本补这一缺口。

数据源：tdx-web（与 tdx 板块/分钟同源，保证与通达信看盘软件口径一致）。
fuyao/同花顺通道对深证指数返回 Unknown thscode，故不用。

用法：
    python3 sync_watch_index_daily.py [--db PATH] [--api-url URL] [--days N]
                                      [--watchlist PATH] [--dry-run]
"""
from __future__ import annotations

import argparse
import json
import os
import sqlite3
import sys
import urllib.parse
import urllib.request

DEFAULT_DB = os.environ.get(
    "MYSTERY_DB_PATH", "/home/ubuntu/stock/data/db/mystery_cache.db"
)
DEFAULT_API = os.environ.get("TDX_API_URL", "http://127.0.0.1:8080/api")
DEFAULT_WL = os.environ.get(
    "MYSTERY_WATCHLIST",
    "/home/ubuntu/stock/czsc_mi/data/watchlist.json",
)


def load_watch_indexes(path: str) -> list[dict]:
    """从自选读取走 stock_kline_data 的指数，返回 [{symbol, db_code, tdx_code, name}]。"""
    with open(path, encoding="utf-8") as fh:
        d = json.load(fh)
    items = d if isinstance(d, list) else d.get("items", [])
    out: list[dict] = []
    seen: set[str] = set()
    for it in items:
        sym = str(it.get("symbol", "")).strip()
        digits = "".join(c for c in sym if c.isdigit())
        if len(digits) != 6:
            continue
        left, _, right = sym.partition(".")
        ru = right.upper()
        tdx_code = db_code = None
        # 后缀格式 399967.SZ / 000001.SH
        if len(left) == 6 and ru in ("SZ", "SH"):
            if ru == "SZ" and digits.startswith("399"):
                tdx_code, db_code = "sz" + digits, "sz." + digits
            elif ru == "SH" and (digits.startswith("000") or digits.startswith("300")):
                tdx_code, db_code = "sh" + digits, "sh." + digits
        # 前缀格式 sz.399967 / sh.000001
        elif left.lower() in ("sz", "sh") and len(right) == 6:
            ex = left.lower()
            if ex == "sz" and digits.startswith("399"):
                tdx_code, db_code = "sz" + digits, "sz." + digits
            elif ex == "sh" and (digits.startswith("000") or digits.startswith("300")):
                tdx_code, db_code = "sh" + digits, "sh." + digits
        if not tdx_code or db_code in seen:
            continue
        seen.add(db_code)
        out.append({
            "symbol": sym,
            "db_code": db_code,
            "tdx_code": tdx_code,
            "name": it.get("name") or sym,
        })
    return out


def fetch_index_daily(tdx_code: str, api_url: str, timeout: float) -> list[dict]:
    """拉指数日K并还原量纲。返回按日期升序的 rows。"""
    url = f"{api_url.rstrip('/')}/index/all?" + urllib.parse.urlencode(
        {"code": tdx_code}
    )
    req = urllib.request.Request(url, headers={"User-Agent": "czsc-mi/0.5"})
    with urllib.request.urlopen(req, timeout=timeout) as resp:
        payload = json.loads(resp.read().decode("utf-8", errors="replace"))
    if payload.get("code") != 0:
        raise RuntimeError(f"业务错误 {tdx_code}: {payload.get('message')}")
    items = ((payload or {}).get("data") or {}).get("list") or []
    rows: list[dict] = []
    prev_close: float | None = None
    for it in items:
        try:
            close = float(it.get("Close", 0)) / 1000.0
            if close <= 0:
                continue
            date = str(it.get("Time", ""))[:10]
            if len(date) != 10:
                continue
            pre = prev_close if prev_close is not None else float(it.get("Last", 0)) / 1000.0
            if pre <= 0:
                pre = close
            rows.append({
                "date": date,
                "open": float(it.get("Open", 0)) / 1000.0,
                "high": float(it.get("High", 0)) / 1000.0,
                "low": float(it.get("Low", 0)) / 1000.0,
                "close": close,
                "preclose": round(pre, 4),
                "volume": float(it.get("Volume", 0)) * 100.0,
                "amount": float(it.get("Amount", 0)) / 1000.0,
                "pctChg": round((close / pre - 1.0) * 100.0, 4) if pre > 0 else 0.0,
            })
            prev_close = close
        except (TypeError, ValueError):
            continue
    rows.sort(key=lambda r: r["date"])
    # 同日去重（保留最后一条）
    dedup = {}
    for r in rows:
        dedup[r["date"]] = r
    return [dedup[k] for k in sorted(dedup)]


def upsert(conn: sqlite3.Connection, code: str, rows: list[dict]) -> int:
    sql = """INSERT OR REPLACE INTO stock_kline_data
        (code,date,period,open,high,low,close,preclose,volume,amount,
         adjustflag,turn,tradestatus,pctChg,isST,turn_source)
        VALUES (?,?,'daily',?,?,?,?,?,?,?,?,?,?,?,?,?)"""
    data = [
        (code, r["date"], r["open"], r["high"], r["low"], r["close"],
         r["preclose"], r["volume"], r["amount"], None, None, 1,
         r["pctChg"], 0, "tdx_api")
        for r in rows
    ]
    conn.executemany(sql, data)
    return len(data)


def ensure_name(conn: sqlite3.Connection, code: str, name: str) -> None:
    row = conn.execute(
        "SELECT code_name FROM stock_industry_info WHERE code=?", (code,)
    ).fetchone()
    if row is None:
        conn.execute(
            "INSERT INTO stock_industry_info (code, code_name) VALUES (?,?)", (code, name)
        )
    elif not row[0]:
        conn.execute(
            "UPDATE stock_industry_info SET code_name=? WHERE code=?", (name, code)
        )


def main() -> int:
    import argparse
    ap = argparse.ArgumentParser(description="sync watchlist index daily bars from tdx-web")
    ap.add_argument("--db", default=os.environ.get("MYSTERY_DB_PATH", "/home/ubuntu/stock/data/db/mystery_cache.db"))
    ap.add_argument("--watchlist", default="")
    ap.add_argument("--api-url", default=os.environ.get("TDX_API_URL", "http://127.0.0.1:8080/api"))
    ap.add_argument("--days", type=int, default=0, help="只保留最近 N 根，0=全部")
    ap.add_argument("--timeout", type=float, default=15.0)
    ap.add_argument("--dry-run", action="store_true")
    args = ap.parse_args()

    wl = args.watchlist or os.environ.get(
        "MYSTERY_WATCHLIST", "/home/ubuntu/stock/czsc_mi/data/watchlist.json"
    )
    targets = load_indexes_from_watchlist(wl)
    out: dict = {"ok": True, "db": args.db, "watchlist": wl,
                 "dry_run": args.dry_run, "items": []}
    conn = None if args.dry_run else sqlite3.connect(args.db, timeout=20)
    try:
        for t in targets:
            item: dict = {"symbol": t["symbol"], "tdx_code": t["tdx_code"]}
            try:
                rows = fetch_index_daily(t["tdx_code"], args.api_url, args.timeout)
                if args.days > 0:
                    rows = rows[-args.days:]
                item["bars"] = len(rows)
                if rows:
                    item["last_date"] = rows[-1]["date"]
                    item["last_close"] = round(rows[-1]["close"], 4)
                if conn and rows:
                    item["upserted"] = upsert(conn, t["db_code"], rows)
                    ensure_name(conn, t["db_code"], t["name"])
            except Exception as exc:  # noqa: BLE001
                item["ok"] = False
                item["error"] = str(exc)[:200]
                out["ok"] = False
            out["items"].append(item)
        if conn:
            conn.commit()
    finally:
        if conn:
            conn.close()
    print(json.dumps(out, ensure_ascii=False))
    return 0 if out["ok"] else 1


# 别名，便于测试
load_indexes_from_watchlist = load_watch_indexes

if __name__ == "__main__":
    sys.exit(main())

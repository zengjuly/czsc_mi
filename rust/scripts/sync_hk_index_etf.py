#!/usr/bin/env python3
"""W549：港股指数跟踪 ETF 日K同步（外部数据源，保留 Python）。

从 tdx-api（/api/kline-all，价格 ×1000）拉映射表里的 ETF 日 K，
还原价格后按 (code,date,period) 幂等 upsert 进 stock_kline_data，
并补一条 stock_industry_info 名称记录（供统一搜索/名称补全/自选使用）。

映射来自 crates/mystery-server/src/hk_index_etfs.json（与 Rust 侧共用同一份配置），
新增港股指数只改那份 JSON，无需改本脚本。

用法：
    python3 sync_hk_index_etf.py [--db PATH] [--config PATH] [--api-url URL] [--days N] [--dry-run]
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
DEFAULT_CFG = os.path.join(
    os.path.dirname(os.path.dirname(os.path.abspath(__file__))),
    "crates", "mystery-server", "src", "hk_index_etfs.json",
)


def load_config(path: str) -> list[dict]:
    with open(path, encoding="utf-8") as fh:
        cfg = json.load(fh)
    return [m for m in cfg.get("items", []) if m.get("enabled", True)]


def fetch_tdx(tdx_code: str, api_url: str, days: int, timeout: float) -> list[dict]:
    """拉日K并还原价格。返回 [{date,open,high,low,close,volume,amount,preclose,pctChg}, ...]。"""
    url = f"{api_url.rstrip('/')}/kline-all?" + urllib.parse.urlencode(
        {"code": tdx_code, "type": "day"}
    )
    req = urllib.request.Request(url, headers={"User-Agent": "czsc-mi/0.5"})
    with urllib.request.urlopen(req, timeout=timeout) as resp:
        payload = json.loads(resp.read().decode("utf-8", errors="replace"))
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
                "preclose": pre,
                "volume": float(it.get("Volume", 0)),
                "amount": float(it.get("Amount", 0)),
                "pctChg": (close / pre - 1.0) * 100.0,
            })
            prev_close = close
        except (TypeError, ValueError):
            continue
    rows.sort(key=lambda r: r["date"])
    return rows[-days:] if days > 0 else rows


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
    cur = conn.execute("SELECT code_name FROM stock_industry_info WHERE code=?", (code,))
    row = cur.fetchone()
    if row is None:
        conn.execute(
            "INSERT INTO stock_industry_info (code, code_name) VALUES (?,?)", (code, name)
        )
    elif not row[0]:
        conn.execute(
            "UPDATE stock_industry_info SET code_name=? WHERE code=?", (name, code)
        )


def main() -> int:
    ap = argparse.ArgumentParser(description="sync HK index tracking ETF daily bars")
    ap.add_argument("--db", default=DEFAULT_DB)
    ap.add_argument("--config", default=DEFAULT_CFG)
    ap.add_argument("--api-url", default=DEFAULT_API)
    ap.add_argument("--days", type=int, default=0, help="只保留最近 N 根，0=全部")
    ap.add_argument("--timeout", type=float, default=15.0)
    ap.add_argument("--dry-run", action="store_true")
    args = ap.parse_args()

    mappings = load_config(args.config)
    out: dict = {"ok": True, "db": args.db, "dry_run": args.dry_run, "items": []}

    conn = None if args.dry_run else sqlite3.connect(args.db, timeout=20)
    try:
        for m in mappings:
            code, tdx, name = m["etf_code"], m["tdx_code"], m.get("index_name") or m["etf_name"]
            item: dict = {"index": m.get("index_name"), "etf_code": code, "tdx_code": tdx}
            try:
                rows = fetch_tdx(tdx, args.api_url, args.days, args.timeout)
                item["bars"] = len(rows)
                if rows:
                    item["last_date"] = rows[-1]["date"]
                    item["last_close"] = round(rows[-1]["close"], 4)
                if conn and rows:
                    item["upserted"] = upsert(conn, code, rows)
                    ensure_name(conn, code, name)
            except Exception as exc:  # noqa: BLE001 — 单只失败不影响其它 ETF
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


if __name__ == "__main__":
    sys.exit(main())

#!/usr/bin/env python3
# -*- coding: utf-8 -*-
"""W263 落地：从 injoyai/tdx 网络 HTTP 服务同步板块信息层到本地 DB。
数据源：O3 tdx-info HTTP :18081（通达信服务器协议直连，非 tdx_local 本地文件）
  GET /tdx/zs                              -> 604 条板块名<->880代码映射(含 Ref=T码)
  GET /tdx/hy                              -> 5671 只个股行业归属(通达信T码+申万X码)
  GET /block/data/index?file=block_gn.dat  -> 269 概念板块成分股+回填指数代码
落库：独立新表 tdx_sector_meta / tdx_sector_members / tdx_stock_industry
      (source 固定 injoyai_tdx, 不污染现有 ths_/sector_meta 数据)
用法：python sync_tdx_info.py [--api http://127.0.0.1:18081] [--db PATH]
"""
import argparse
import datetime
import json
import sqlite3
import sys
import urllib.request

DEF_API = "http://127.0.0.1:18081"
DEF_DB = "/home/ubuntu/stock/data/db/mystery_cache.db"
SOURCE = "injoyai_tdx"


def get_json(api, path, timeout=90):
    with urllib.request.urlopen(api + path, timeout=timeout) as r:
        return json.load(r)


def data_list(d):
    return d.get("data") or []


def ensure_tables(conn):
    conn.executescript("""
        CREATE TABLE IF NOT EXISTS tdx_sector_meta (
            code TEXT NOT NULL, name TEXT, type INTEGER, subtype INTEGER,
            ref TEXT, source TEXT NOT NULL, updated_at TEXT,
            PRIMARY KEY(code, source)
        );
        CREATE TABLE IF NOT EXISTS tdx_sector_members (
            sector_code TEXT NOT NULL, stock_code TEXT NOT NULL,
            source TEXT NOT NULL, updated_at TEXT,
            PRIMARY KEY(sector_code, stock_code, source)
        );
        CREATE TABLE IF NOT EXISTS tdx_stock_industry (
            code TEXT NOT NULL, market INTEGER, tdx_hy TEXT, sw_hy TEXT,
            source TEXT NOT NULL, updated_at TEXT,
            PRIMARY KEY(code, source)
        );
        CREATE INDEX IF NOT EXISTS idx_tdx_members_stock ON tdx_sector_members(stock_code);
        CREATE INDEX IF NOT EXISTS idx_tdx_industry_hy ON tdx_stock_industry(tdx_hy);
    """)


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--api", default=DEF_API)
    ap.add_argument("--db", default=DEF_DB)
    args = ap.parse_args()

    now = datetime.datetime.now().isoformat(timespec="seconds")
    h = get_json(args.api, "/", timeout=10)
    if not (h.get("data") or {}).get("status") == "running":
        print("ERROR: tdx-info 服务未就绪", h)
        sys.exit(1)

    conn = sqlite3.connect(args.db)
    ensure_tables(conn)

    # 1) /tdx/zs 板块映射
    zs = data_list(get_json(args.api, "/tdx/zs"))
    conn.execute("DELETE FROM tdx_sector_meta WHERE source=?", (SOURCE,))
    conn.executemany(
        "INSERT OR REPLACE INTO tdx_sector_meta VALUES(?,?,?,?,?,?,?)",
        [(str(x.get("Code", "")), x.get("Name"), x.get("Type"), x.get("SubType"),
          x.get("Ref"), SOURCE, now) for x in zs if x.get("Code")],
    )
    n_zs = conn.execute("SELECT count(*) FROM tdx_sector_meta WHERE source=?", (SOURCE,)).fetchone()[0]

    # 2) /tdx/hy 行业归属
    hy = data_list(get_json(args.api, "/tdx/hy"))
    conn.execute("DELETE FROM tdx_stock_industry WHERE source=?", (SOURCE,))
    conn.executemany(
        "INSERT OR REPLACE INTO tdx_stock_industry VALUES(?,?,?,?,?,?)",
        [(str(x.get("Code", "")), x.get("Market"), x.get("TdxHy"), x.get("SwHy"),
          SOURCE, now) for x in hy if x.get("Code")],
    )
    n_hy = conn.execute("SELECT count(*) FROM tdx_stock_industry WHERE source=?", (SOURCE,)).fetchone()[0]

    # 3) /block/data/index 概念板块成分
    gn = data_list(get_json(args.api, "/block/data/index?file=block_gn.dat"))
    conn.execute("DELETE FROM tdx_sector_members WHERE source=?", (SOURCE,))
    rows = []
    for b in gn:
        sc = str(b.get("Index") or "")
        if not sc:
            continue
        for c in (b.get("Codes") or []):
            rows.append((sc, str(c), SOURCE, now))
    conn.executemany("INSERT OR REPLACE INTO tdx_sector_members VALUES(?,?,?,?)", rows)
    n_mem = conn.execute("SELECT count(*) FROM tdx_sector_members WHERE source=?", (SOURCE,)).fetchone()[0]
    n_blk = conn.execute("SELECT count(DISTINCT sector_code) FROM tdx_sector_members WHERE source=?", (SOURCE,)).fetchone()[0]

    conn.commit()
    conn.close()

    # 4) 关键断言（W260 代码体系实证）
    c = sqlite3.connect(args.db)
    seed = c.execute("SELECT code,name FROM tdx_sector_meta WHERE name='种业'").fetchall()
    c.close()
    ok = (n_zs >= 600 and n_hy >= 5000 and n_mem >= 2000 and
          any(code == "880710" for code, _ in seed))
    print(json.dumps({
        "source": SOURCE, "updated_at": now,
        "sector_meta": n_zs, "stock_industry": n_hy,
        "sector_members": n_mem, "member_blocks": n_blk,
        "seed_种业": seed,
        "result": "OK" if ok else "WARN",
    }, ensure_ascii=False, indent=2))
    sys.exit(0 if ok else 2)


if __name__ == "__main__":
    main()

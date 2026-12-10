#!/usr/bin/env python3
# -*- coding: utf-8 -*-
"""W559：自选股名称回填 + 全量名称缓存生成。

多数据源合并为「纯数字代码 -> 名称」映射（纯数字 key 规避交易所后缀歧义）：
  1) stock_industry_info（A股，经 SQL 网关本地全表）
  2) akshare.fund_name_em（公募基金全量，~3万条）
  3) tdx codes.db（通达信本地证券表，含债券/基金）
  4) 东方财富 fundsearch（仅对上述未命中的代码逐只兜底，并发）

产出：
  - name_cache.json：全量映射，供 Rust 导入路径读取（无网络依赖）
  - 回填 watchlist.json 中 name 为空的项（带时间戳备份）

用法：
  python3 backfill_watchlist_names.py [--dry-run] [--no-online]
"""
import argparse
import json
import os
import shutil
import sqlite3
import sys
import time
import urllib.request
from concurrent.futures import ThreadPoolExecutor, as_completed

WATCHLIST = os.environ.get(
    "MYSTERY_WATCHLIST", "/home/ubuntu/stock/czsc_mi/data/watchlist.json")
CACHE_PATH = os.environ.get(
    "MYSTERY_NAME_CACHE", "/home/ubuntu/stock/czsc_mi/data/name_cache.json")
BACKUP_DIR = os.environ.get(
    "MYSTERY_WL_BACKUP_DIR", "/home/ubuntu/.local/state/czsc-mi/watchlist_backups")
SQL_URL = os.environ.get("MYSTERY_SQL_URL", "http://127.0.0.1:18610/sql")
TDX_CODES_DB = os.environ.get(
    "MYSTERY_TDX_CODES_DB", "/home/ubuntu/stock/tdx-api/data/database/codes.db")

UA = {"User-Agent": "Mozilla/5.0 (Windows NT 10.0; Win64; x64)"}


def log(*a):
    print("[backfill]", *a, flush=True)


def sql_all(sql, params=None):
    req = urllib.request.Request(
        SQL_URL,
        data=json.dumps({"sql": sql, "params": params or []}).encode("utf-8"),
        headers={"Content-Type": "application/json"})
    with urllib.request.urlopen(req, timeout=10) as r:
        d = json.loads(r.read().decode("utf-8"))
    return d.get("rows", [])


def build_local_map():
    """本地三源合并（快，无网络），返回 {digits: name}。"""
    m = {}

    # 1) A股 stock_industry_info（库内格式 sh.600519 / sz.000001）
    try:
        rows = sql_all("SELECT code, code_name FROM stock_industry_info")
        n = 0
        for row in rows:
            if len(row) >= 2 and row[0] and row[1]:
                code = str(row[0])
                digits = code.split(".")[-1]
                if digits.isdigit() and digits not in m:
                    m[digits] = str(row[1])
                    n += 1
        log("stock_industry_info:", n)
    except Exception as e:
        log("stock_industry_info ERR:", str(e)[:120])

    # 2) akshare 公募基金全量
    try:
        import akshare as ak
        df = ak.fund_name_em()
        cols = list(df.columns)
        cc, nc = cols[0], cols[2]  # 基金代码 / 基金简称
        n = 0
        for rec in df.to_dict("records"):
            code = str(rec[cc]).strip()
            if code.isdigit() and code not in m:
                m[code] = str(rec[nc]).strip()
                n += 1
        log("akshare fund_name_em:", n, "(total map", len(m), ")")
    except Exception as e:
        log("akshare ERR:", str(e)[:120])

    # 3) tdx codes.db（通达信证券表，含债券/基金）
    try:
        con = sqlite3.connect(TDX_CODES_DB)
        n = 0
        for code, name in con.execute("SELECT Code, Name FROM codes"):
            code = str(code).strip()
            if code.isdigit() and code not in m and name:
                m[code] = str(name).strip()
                n += 1
        con.close()
        log("tdx codes.db:", n, "(total map", len(m), ")")
    except Exception as e:
        log("tdx codes.db ERR:", str(e)[:120])

    return m


def em_lookup(code):
    """东方财富 fundsearch 单只精确查名，返回 (code, name) 或 None。"""
    url = ("https://fundsuggest.eastmoney.com/FundSearch/api/"
           "FundSearchAPI.ashx?m=1&key=" + code)
    try:
        req = urllib.request.Request(url, headers=UA)
        with urllib.request.urlopen(req, timeout=6) as r:
            d = json.loads(r.read().decode("utf-8", "ignore"))
        for x in d.get("Datas", []):
            if str(x.get("CODE", "")).strip() == code:
                name = str(x.get("NAME", "")).strip()
                if name:
                    return (code, name)
    except Exception:
        pass
    return None


def online_fill(m, codes, workers=8):
    """对本地未命中的代码并发走东方财富兜底，合并进 m。"""
    todo = [c for c in codes if c not in m]
    if not todo:
        log("online: nothing to fill")
        return
    log("online lookup for", len(todo), "codes (workers=%d)" % workers)
    t0 = time.time()
    hit = 0
    with ThreadPoolExecutor(max_workers=workers) as ex:
        futs = {ex.submit(em_lookup, c): c for c in todo}
        for fut in as_completed(futs):
            r = fut.result()
            if r:
                m[r[0]] = r[1]
                hit += 1
    log("online hit:", hit, "in", round(time.time() - t0, 1), "s; total map", len(m))


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--dry-run", action="store_true", help="只统计，不写回")
    ap.add_argument("--no-online", action="store_true", help="跳过东方财富在线兜底")
    args = ap.parse_args()

    t0 = time.time()
    wl = json.load(open(WATCHLIST, encoding="utf-8"))
    log("watchlist items:", len(wl))

    m = build_local_map()

    # 需要回填的目标代码（watchlist 里 name 为空的）
    targets = []
    for x in wl:
        name = str(x.get("name", "")).strip()
        sym = str(x.get("symbol", ""))
        digits = sym.split(".")[0]
        if not name and digits.isdigit():
            targets.append(digits)
    targets = list(dict.fromkeys(targets))
    log("empty-name target codes:", len(targets))

    if not args.no_online:
        online_fill(m, targets)

    # 覆盖率统计
    filled = [c for c in targets if c in m]
    missed = [c for c in targets if c not in m]
    log("coverage:", len(filled), "/", len(targets))
    if missed:
        log("still missing:", missed[:20], ("..." if len(missed) > 20 else ""))

    # 写全量缓存
    if not args.dry_run:
        tmp = CACHE_PATH + ".tmp"
        with open(tmp, "w", encoding="utf-8") as f:
            json.dump(m, f, ensure_ascii=False, separators=(",", ":"))
        os.replace(tmp, CACHE_PATH)
        log("cache written:", CACHE_PATH, "entries:", len(m),
            "size:", round(os.path.getsize(CACHE_PATH) / 1024 / 1024, 2), "MB")

    # 回填 watchlist
    changed = 0
    for x in wl:
        if str(x.get("name", "")).strip():
            continue
        digits = str(x.get("symbol", "")).split(".")[0]
        if digits in m:
            x["name"] = m[digits]
            changed += 1

    if args.dry_run:
        log("DRY-RUN would fill", changed, "items")
        for x in wl[:15]:
            log("  ", x.get("symbol"), "->", repr(x.get("name")))
        return

    if changed:
        os.makedirs(BACKUP_DIR, exist_ok=True)
        ts = time.strftime("%Y%m%d_%H%M%S")
        bak = os.path.join(BACKUP_DIR, "W559_%s_watchlist.json" % ts)
        shutil.copy2(WATCHLIST, bak)
        tmp = WATCHLIST + ".tmp"
        with open(tmp, "w", encoding="utf-8") as f:
            json.dump(wl, f, ensure_ascii=False, indent=2)
        os.replace(tmp, WATCHLIST)
        log("watchlist filled:", changed, "backup:", bak)
    else:
        log("no changes to watchlist")

    log("DONE in", round(time.time() - t0, 1), "s")


if __name__ == "__main__":
    main()

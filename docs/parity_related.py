#!/usr/bin/env python3
# -*- coding: utf-8 -*-
"""W536 对拍：通达信行业 related 强相关个股，Rust vs Python 逐字段比对。

Python 侧复用 mystery._related_stocks 的算法，仅把成分来源切到 tdx_industry_member。
"""
import json, subprocess, sys
import numpy as np
import pandas as pd
import sqlite3

sys.path.insert(0, "/home/ubuntu/stock/czsc_mi")

BIN = "/home/ubuntu/czsc_rust_dev/rust/target/debug/mystery-server"
DB = "/home/ubuntu/stock/data/db/mystery_cache.db"
MANIFEST = "/home/ubuntu/czsc_rust_dev/rust/crates/mystery-server/src/tdx_classic_56.json"
inds = json.load(open(MANIFEST, encoding="utf-8"))["industries"]

conn = sqlite3.connect(DB)

def py_related(sector_code, top_n=8, corr_window=60):
    # 板块收益率（取尾部 max(15,corr_window)）
    rows = conn.execute("SELECT trade_date,close FROM sector_kline WHERE sector_code=? ORDER BY trade_date ASC", (sector_code,)).fetchall()
    closes = [r[1] for r in rows if r[1] and r[1] > 0]
    dates = [str(r[0])[:10] for r in rows if r[1] and r[1] > 0]
    if len(closes) < 16: return []
    ret_dates, ret_vals = [], []
    for i in range(1, len(closes)):
        if closes[i-1] != 0:
            ret_dates.append(dates[i]); ret_vals.append(closes[i]/closes[i-1]-1)
    start = len(ret_dates) - max(15, corr_window)
    rd = ret_dates[max(0,start):]; rv = ret_vals[max(0,start):]
    if len(rd) < 15: return []
    min_date = min(rd)
    # 成分（tdx_industry_member）
    codes = [r[0] for r in conn.execute("SELECT stock_code FROM tdx_industry_member WHERE sector_code=? ORDER BY stock_code LIMIT 250", (sector_code,)).fetchall()]
    if not codes: return []
    ph = ",".join("?" for _ in codes)
    krows = conn.execute("SELECT code,date,close FROM stock_kline_data WHERE period='daily' AND date>=? AND code IN (%s)" % ph, [min_date]+codes).fetchall()
    frame = {}
    for code, date, close in krows:
        if close and close > 0:
            frame.setdefault(code, {})[str(date)[:10]] = float(close)
    names = {r[0]: (r[1] or "") for r in conn.execute("SELECT code,code_name FROM stock_industry_info").fetchall()}
    scored = []
    for code, series in frame.items():
        common = [d for d in rd if d in series]
        if len(common) < 15: continue
        sv = np.array([series[d] for d in common], dtype=float)
        sr = np.array([rv[rd.index(d)] for d in common], dtype=float)
        if np.std(sv)==0 or np.std(sr)==0: continue
        corr = float(np.corrcoef(sv, sr)[0,1])
        if corr != corr: continue
        scored.append({"symbol": code, "name": names.get(code, ""), "corr": round(corr,3)})
    scored.sort(key=lambda d: (-d["corr"], d["symbol"]))
    return scored[:max(1, top_n)]

diffs = []
checked = 0
for it in inds:
    name, code = it["name"], "tdx_" + it["code"]
    p = subprocess.run([BIN, "--market-detail-native", "sector", code, name],
                       capture_output=True, text=True, timeout=30)
    try:
        rd = json.loads(p.stdout)["data"]["related"]
    except Exception as e:
        diffs.append((name, "RUST_ERR", str(e)[:50])); continue
    py = py_related(code)
    checked += 1
    # 逐字段: symbol/name/corr（Rust top8）
    if len(rd) != len(py):
        diffs.append((name, "LEN", len(rd), len(py)))
        continue
    for a, b in zip(rd, py):
        for k in ("symbol", "name", "corr"):
            if a.get(k) != b.get(k):
                diffs.append((name, k, a.get(k), b.get(k)))
conn.close()
print("=== 对拍结果 ===")
print("行业", checked, "/", len(inds), " 差异", len(diffs))
for d in diffs[:50]: print("DIFF", d)
if not diffs: print("related 全部零差异（symbol/name/corr，top8）")

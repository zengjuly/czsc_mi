#!/usr/bin/env python3
# -*- coding: utf-8 -*-
"""W535 对拍：56 个通达信经典行业，Rust market-detail-native vs Python 基准逐字段比对。"""
import json, os, subprocess, sys
sys.path.insert(0, "/home/ubuntu/stock/czsc_mi")
from mystery.core.resonance import calculate_industry_score_from_sector
import sqlite3, pandas as pd

BIN = "/home/ubuntu/czsc_rust_dev/rust/target/release/mystery-server"
DB = "/home/ubuntu/stock/data/db/mystery_cache.db"
MANIFEST = "/home/ubuntu/czsc_rust_dev/rust/crates/mystery-server/src/tdx_classic_56.json"

inds = json.load(open(MANIFEST, encoding="utf-8"))["industries"]
conn = sqlite3.connect(DB)
diffs = []
checked = 0
for it in inds:
    name, c6 = it["name"], it["code"]
    tdx = "tdx_" + c6
    # Rust
    p = subprocess.run([BIN, "--market-detail-native", "sector", tdx, name],
                       capture_output=True, text=True, timeout=20)
    try:
        rd = json.loads(p.stdout)
        rdata = rd["data"]
    except Exception as e:
        diffs.append((name, c6, "RUST_PARSE", str(e)[:60], p.stdout[:80], p.stderr[:80]))
        continue
    # Python
    rows = conn.execute("SELECT trade_date, close, amount FROM sector_kline WHERE sector_code=? ORDER BY trade_date ASC", (tdx,)).fetchall()
    if len(rows) < 20:
        diffs.append((name, c6, "PY_NO_DATA", len(rows), "", ""))
        continue
    df = pd.DataFrame([{"日期": r[0], "收盘价": r[1], "成交额": r[2]} for r in rows])
    pscore = calculate_industry_score_from_sector(df)
    closes = [r[1] for r in rows if r[1]]
    pclose = round(closes[-1], 2)
    pc5 = round((closes[-1]/closes[-6]-1)*100, 2) if len(closes)>=6 and closes[-6] else None
    pc20 = round((closes[-1]/closes[-21]-1)*100, 2) if len(closes)>=21 and closes[-21] else None
    pdate = rows[-1][0]
    # compare
    rclose = round(rdata.get("close") or 0, 2)
    checks = {
        "strength_score": (rdata.get("strength_score"), pscore),
        "close": (rclose, pclose),
        "chg_5d": (rdata.get("chg_5d"), pc5),
        "chg_20d": (rdata.get("chg_20d"), pc20),
        "date": (rdata.get("date"), pdate),
    }
    checked += 1
    for k, (rv, pv) in checks.items():
        if isinstance(rv, (int, float)) and isinstance(pv, (int, float)):
            ok = abs(rv - pv) < 0.02
        else:
            ok = rv == pv
        if not ok:
            diffs.append((name, c6, k, rv, pv, ""))
conn.close()
print("=== 对拍结果 ===")
print("行业数", checked, "/", len(inds), " 差异数", len(diffs))
for d in diffs[:40]:
    print("DIFF", d)
if not diffs:
    print("全部字段零差异（强度分/收盘/5日/20日/日期）")

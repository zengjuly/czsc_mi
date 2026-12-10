#!/usr/bin/env python3
# -*- coding: utf-8 -*-
"""W560：从通达信全量代码表生成「纯6位代码 -> 交易所」缓存。

通达信 .blk 只有纯代码，系统按股票规则（5/6/9→SH，其余→SZ）猜市场，
把沪市债券/基金（16/03/000 段）误判为 .SZ。本缓存用通达信官方代码表
codes.db（含 sh/sz/bj）给出权威交易所，供 Rust 导入时定市场。

只写「唯一命中」的代码；沪深同码歧义的不写（交由原规则处理，避免误判）。
输出：market_cache.json  {"160094":"SH","000001":"SZ",...}
"""
import json
import os
import sqlite3

OUT = os.environ.get("MYSTERY_MARKET_CACHE", "/home/ubuntu/stock/czsc_mi/data/market_cache.json")
TDX = os.environ.get("MYSTERY_TDX_CODES_DB", "/home/ubuntu/stock/tdx-api/data/database/codes.db")

con = sqlite3.connect(TDX)
by_code = {}
for code, ex in con.execute("select Code, Exchange from codes"):
    if not code:
        continue
    by_code.setdefault(str(code).strip(), set()).add(str(ex).strip().upper())
con.close()

m = {}
for code, exs in by_code.items():
    if len(exs) == 1 and len(code) == 6 and code.isdigit():
        m[code] = next(iter(exs))

tmp = OUT + ".tmp"
with open(tmp, "w", encoding="utf-8") as f:
    json.dump(m, f, ensure_ascii=False, separators=(",", ":"))
os.replace(tmp, OUT)
print("[market_cache] entries", len(m))
for c in ["160094", "160356", "000051", "000001", "600519", "160311"]:
    print(" ", c, "->", m.get(c, "(歧义/无,不写)"))

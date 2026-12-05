#!/usr/bin/env python3
# -*- coding: utf-8 -*-
"""W535 对拍基准：通达信经典 56 行业「行业板块」sheet 研判（Python 参考实现）。

与 Rust native_scan_report::sector_rows / tdx_industries 严格同口径：
- 清单：同目录 tdx_classic_56.json（56 个，剔除铁路880457）
- 取数：sector_kline where sector_code=tdx_880xxx（tdx-api 灌库，外部服务保持 Python）
- 强度分：复用原版 calculate_industry_score_from_sector（0~25，>12.5 向上）
- 排序：强度分降序，全部 56 个行业均输出（不截断）
输出 JSON，供与 Rust 报告 sheet 逐字段对拍。
"""
import json
import os
import sqlite3
import sys

DB = os.environ.get("MYSTERY_DB_PATH", "/home/ubuntu/stock/data/db/mystery_cache.db")
MANIFEST = os.path.join(os.path.dirname(os.path.abspath(__file__)), "tdx_classic_56.json")
sys.path.insert(0, "/home/ubuntu/stock/czsc_mi")

from mystery.core.resonance import calculate_industry_score_from_sector  # noqa: E402


def main():
    with open(MANIFEST, encoding="utf-8") as f:
        inds = json.load(f)["industries"]
    conn = sqlite3.connect(DB)
    conn.row_factory = sqlite3.Row
    out = []
    for it in inds:
        code = "tdx_" + it["code"]
        rows = conn.execute(
            "SELECT trade_date, close, amount, sector_name FROM sector_kline "
            "WHERE sector_code=? ORDER BY trade_date ASC", (code,)).fetchall()
        if len(rows) < 20:
            continue
        import pandas as pd
        df = pd.DataFrame([{"日期": r["trade_date"], "收盘价": r["close"], "成交额": r["amount"]} for r in rows])
        score = calculate_industry_score_from_sector(df)
        closes = [r["close"] for r in rows if r["close"]]
        c5 = round((closes[-1] / closes[-6] - 1) * 100, 2) if len(closes) >= 6 and closes[-6] else None
        c20 = round((closes[-1] / closes[-21] - 1) * 100, 2) if len(closes) >= 21 and closes[-21] else None
        ma20 = sum(closes[-20:]) / 20
        out.append({
            "板块": it["name"], "代码": code, "日期": rows[-1]["trade_date"],
            "收盘": round(closes[-1], 2), "涨跌幅5日": c5, "涨跌幅20日": c20,
            "强度分": score, "强度方向": "偏强" if score > 12.5 else "偏弱",
            "一级归口": it["level1"],
        })
    conn.close()
    out.sort(key=lambda d: (-d["强度分"] if d["强度分"] is not None else 1e9))
    print(json.dumps({"n": len(out), "items": out}, ensure_ascii=False, indent=2))


if __name__ == "__main__":
    main()

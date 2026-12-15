# -*- coding: utf-8 -*-
"""W575 三项修复单测：扫描池过滤 / trade_date / 日报Excel链接（纯函数，不需DB写）。"""
import pytest, sys, os
sys.path.insert(0, "/home/ubuntu/stock/external-tools")

def test_filter_drops_sector_index():
    from mystery.services.scan import _is_scan_equity, _filter_scan_universe
    bad = ["880418.SH", "881105.SH", "999999.SH", "399967.SZ", "275017.SZ", "tdx_880360"]
    good = ["600519.SH", "000001.SZ", "300750.SZ", "688599.SH", "920839.BJ", "159742.SZ", "302132.SZ"]
    for c in bad:
        assert not _is_scan_equity(c), c
    for c in good:
        assert _is_scan_equity(c), c
    kept, dropped = _filter_scan_universe(bad + good)
    assert len(kept) == len(good) and len(dropped) == len(bad)

def test_filter_real_watchlist_22():
    import json, sqlite3
    from mystery.services.scan import _filter_scan_universe
    wl = json.load(open("/home/ubuntu/stock/mystery-runtime/data/watchlist.json", encoding="utf-8"))
    def norm(x):
        return str(x.get("code") or x.get("symbol") or "") if isinstance(x, dict) else str(x)
    codes = [c for c in (norm(x) for x in wl) if c]
    kept, dropped = _filter_scan_universe(codes)
    assert len(codes) == 164 and len(kept) == 142 and len(dropped) == 22
    c = sqlite3.connect("/home/ubuntu/stock/data/db/mystery_cache.db")
    ok = set(r[0] for r in c.execute("SELECT symbol FROM scan_results WHERE job_id=57"))
    c.close()
    assert not [s for s in ok if s not in set(kept)]  # 不误杀

def test_daily_excel_prefers_job_report():
    from mystery.services.scan_notify import find_job_excel, find_latest_daily_excel
    j = find_job_excel(57, report_dir="/home/ubuntu/stock/output")
    assert j.endswith("扫描报告_job57_20261215.xlsx")
    old = find_latest_daily_excel(report_dir="/home/ubuntu/stock/output")
    assert old.endswith("每日股票分析报告_20261204.xlsx")
    assert j != old

def test_scan_jobs_trade_date_fixed():
    import sqlite3
    c = sqlite3.connect("/home/ubuntu/stock/data/db/mystery_cache.db")
    dates = dict(c.execute("SELECT id, trade_date FROM scan_jobs WHERE id BETWEEN 52 AND 57"))
    c.close()
    assert dates[57] == "2026-12-15" and dates[56] == "2026-12-14"
    assert all(v != "2026-12-04" for v in dates.values())

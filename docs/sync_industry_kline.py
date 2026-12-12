#!/usr/bin/env python3
# -*- coding: utf-8 -*-
"""W535：同步 56 个通达信经典二级行业指数(8803xx~8804xx)日K到 sector_kline。

数据源：O3 tdx-api 容器 GET /api/index/all?code=sh{880xxx}&type=day&limit=1300 —— 外部服务保持 Python。
W565：原 /api/index 默认仅 100 根，导致板块K线远短于个股(1294根)/指数；改用 /api/index/all
取最近 1300 根(2021-08至今)，与个股拉齐，修复完整研判中板块分析K线不足、与个股不对齐。
权威清单：同目录 tdx_classic_56.json（用户提供的经典体系，剔除无行情的铁路880457）。
落库：sector_kline, sector_code=tdx_880xxx, source_type=tdx_api
价格：容器返回值为厘(x100)，close/open/high/low 需 /100 还原为点位。

全量重建策略：先 DELETE 所有 source_type='tdx_api' 的 tdx_880 旧行（含 W262 错位的 34 个），
再按权威清单灌 56 个，保证幂等且名称/代码严格对齐通达信经典体系。
"""
import json
import os
import sqlite3
import sys
import urllib.request
import datetime

DB = os.environ.get("MYSTERY_DB_PATH", "/home/ubuntu/stock/data/db/mystery_cache.db")
API = "http://localhost:8080/api/index/all?code=sh{code}&type=day&limit=1300"
MANIFEST = os.path.join(os.path.dirname(os.path.abspath(__file__)), "tdx_classic_56.json")


def load_industries():
    with open(MANIFEST, encoding="utf-8") as f:
        return json.load(f)["industries"]


def fetch(code, timeout=30):
    # W565：/api/index/all 返回 {data:{count,list}}；兼容旧 /api/index 的 {data:{List}}。
    d = json.load(urllib.request.urlopen(API.format(code=code), timeout=timeout))
    data = d.get("data") or {}
    return data.get("list") or data.get("List") or []


def norm_date(t):
    return str(t)[:10]


def main():
    inds = load_industries()
    conn = sqlite3.connect(DB)
    now = datetime.datetime.now().isoformat(timespec="seconds")
    # 全量重建：先清空 tdx_api 来源的 880 行业旧数据（含 W262 错位 34 个）
    old = conn.execute("SELECT COUNT(*) FROM sector_kline WHERE sector_code LIKE 'tdx_880%' AND source_type='tdx_api'").fetchone()[0]
    conn.execute("DELETE FROM sector_kline WHERE sector_code LIKE 'tdx_880%' AND source_type='tdx_api'")
    conn.commit()
    print("清理旧数据 %d 行" % old)
    total_rows = 0
    ok, fail = [], []
    for it in inds:
        name, idx = it["name"], it["code"]
        try:
            lst = fetch(idx)
        except Exception as e:
            fail.append((name, idx, "fetch:%s" % str(e)[:50]))
            continue
        if not lst:
            fail.append((name, idx, "EMPTY"))
            continue
        scode = "tdx_" + idx
        cnt = 0
        for x in lst:
            dt = norm_date(x.get("Time", ""))
            if not dt:
                continue
            close = (x.get("Close") or 0) / 100.0
            open_ = (x.get("Open") or 0) / 100.0
            high = (x.get("High") or 0) / 100.0
            low = (x.get("Low") or 0) / 100.0
            vol = x.get("Volume") or 0
            amt = x.get("Amount") or 0
            conn.execute(
                "INSERT INTO sector_kline(sector_code,sector_name,trade_date,open,high,low,close,volume,amount,source_type,update_time) "
                "VALUES(?,?,?,?,?,?,?,?,?,?,?)",
                (scode, name, dt, open_, high, low, close, vol, amt, "tdx_api", now),
            )
            cnt += 1
        conn.commit()
        total_rows += cnt
        ok.append((name, idx, cnt))
        print("OK   %-8s %s -> %s rows=%d" % (name, it["level1"], scode, cnt))
    conn.close()
    print("\n=== 汇总 ===")
    print("成功 %d/%d, 失败 %d, 总写入 %d 行" % (len(ok), len(inds), len(fail), total_rows))
    for f in fail:
        print("FAIL", f)
    if len(ok) < len(inds):
        sys.exit(1)


if __name__ == "__main__":
    main()

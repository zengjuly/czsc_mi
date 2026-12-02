#!/usr/bin/env python3
# -*- coding: utf-8 -*-
"""W262 落地：同步 34 个通达信标准行业指数(880段)日K到本地 sector_kline。
数据源：O3 tdx-api 容器 GET /api/index?code=sh{880xxx}&type=day (100根)
落库：sector_kline, sector_code=tdx_880xxx, source_type=tdx_api
价格：容器返回值为厘(x100)，close/open/high/low 需 /100 还原为点位。
"""
import json
import sqlite3
import sys
import urllib.request
import datetime

DB = "/home/ubuntu/stock/data/db/mystery_cache.db"
API = "http://localhost:8080/api/index?code=sh{code}&type=day"

# 34 个二级行业: (名称, T码, 880指数码)
INDUSTRIES = [
    ("化纤", "T0203", "880330"), ("造纸", "T0207", "880350"),
    ("矿物制品", "T0208", "880351"), ("日用化工", "T0301", "880355"),
    ("家用电器", "T0401", "880387"), ("医疗保健", "T0403", "880398"),
    ("家居用品", "T0404", "880399"), ("商贸代理", "T0502", "880414"),
    ("广告包装", "T0602", "880421"), ("文教休闲", "T0603", "880422"),
    ("酒店餐饮", "T0604", "880423"), ("航空", "T0701", "880430"),
    ("船舶", "T0702", "880431"), ("运输设备", "T0703", "880432"),
    ("电气设备", "T0706", "880446"), ("工程机械", "T0707", "880447"),
    ("电器仪表", "T0708", "880448"), ("电信运营", "T0801", "880452"),
    ("公共交通", "T0802", "880453"), ("水务", "T0803", "880454"),
    ("供气供热", "T0804", "880455"), ("环境保护", "T0805", "880456"),
    ("仓储物流", "T0902", "880464"), ("银行", "T1001", "880471"),
    ("证券", "T1002", "880472"), ("保险", "T1003", "880473"),
    ("多元金融", "T1004", "880474"), ("IT设备", "T1201", "880489"),
    ("通信设备", "T1202", "880490"), ("半导体", "T1203", "880491"),
    ("元器件", "T1204", "880492"), ("软件服务", "T1205", "880493"),
    ("互联网", "T1206", "880494"), ("综合类", "T1301", "880497"),
]


def fetch(code, timeout=12):
    d = json.load(urllib.request.urlopen(API.format(code=code), timeout=timeout))
    return (d.get("data") or {}).get("List") or []


def norm_date(t):
    # "2026-12-02T15:00:00+08:00" -> "2026-12-02"
    return str(t)[:10]


def main():
    conn = sqlite3.connect(DB)
    now = datetime.datetime.now().isoformat(timespec="seconds")
    total_rows = 0
    ok, fail = [], []
    for name, tcode, idx in INDUSTRIES:
        try:
            lst = fetch(idx)
        except Exception as e:
            fail.append((name, idx, "fetch:%s" % str(e)[:50]))
            continue
        if not lst:
            fail.append((name, idx, "EMPTY"))
            continue
        scode = "tdx_" + idx
        # 先删旧的同源数据，保证幂等
        conn.execute("DELETE FROM sector_kline WHERE sector_code=? AND source_type='tdx_api'", (scode,))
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
        ok.append((name, idx, cnt, lst[-1].get("Time")))
        print("OK   %-8s %s -> %s rows=%d last=%s" % (name, tcode, scode, cnt, lst[-1].get("Time")))
    conn.close()
    print("\n=== 汇总 ===")
    print("成功 %d/34, 失败 %d, 总写入 %d 行" % (len(ok), len(fail), total_rows))
    for f in fail:
        print("FAIL", f)


if __name__ == "__main__":
    main()

"""W160 回归：观测条件取 K 线必须做 code 归一化 + 分钟表路由。

根因：原 ``_bars`` 直接用规则里的 symbol（如 ``sh600150`` / ``000400.SZ``）
调 ``db.load_kline(symbol, period)``，但：
  1) stock_kline_data 的 code 是 ``sh.600150``（db_code_of 格式），原始 symbol
     查不到 → daily/weekly 恒空；
  2) 30m/60m 数据在 stock_kline_min30 表（code 为 600150.SH、列名为 dt），
     load_kline 根本不读该表 → 分钟恒空。

用户诉求：今日最新 K 线明明已同步入库，手动检测不该报「无K线数据」，
更不该等定时同步。本测试用临时库覆盖全部取数路径。
"""
from __future__ import annotations

import pytest

from mystery.services import watch_service
from mystery.store.db import MysteryDB


def _seed(db_path: str):
    import sqlite3
    c = sqlite3.connect(db_path)
    # 日线：code 为 db_code_of 格式 sh.600150 / sz.000400
    c.execute("CREATE TABLE stock_kline_data (code TEXT, period TEXT, date TEXT, "
              "open REAL, high REAL, low REAL, close REAL, preclose REAL, "
              "volume REAL, amount REAL, adjustflag TEXT, turn REAL, "
              "tradestatus TEXT, pctChg REAL, isST TEXT)")
    for code in ("sh.600150", "sz.000400"):
        for i in range(10):
            c.execute("INSERT INTO stock_kline_data (code,period,date,close) VALUES (?,?,?,?)",
                      (code, "daily", f"2026-11-{i+1:02d}", 10.0 + i))
    # 周线：只给 sh.600150，sz.000400 故意缺失 → 触发重采样兜底
    for i in range(6):
        c.execute("INSERT INTO stock_kline_data (code,period,date,close) VALUES (?,?,?,?)",
                  ("sh.600150", "weekly", f"2026-10-{i+1:02d}", 9.0 + i))
    # 分钟：code 为内部格式 600150.SH / 000400.SZ
    c.execute("CREATE TABLE stock_kline_min30 (code TEXT, period TEXT, dt TEXT, "
              "open REAL, high REAL, low REAL, close REAL, volume REAL, amount REAL, "
              "PRIMARY KEY(code,period,dt))")
    for code in ("600150.SH", "000400.SZ"):
        for period in ("30m", "60m"):
            for i in range(8):
                c.execute("INSERT INTO stock_kline_min30 (code,period,dt,close) "
                          "VALUES (?,?,?,?)",
                          (code, period, f"2026-11-24 {9+i:02d}:00", 20.0 + i))
    c.commit()
    c.close()


@pytest.mark.parametrize("symbol", ["sh600150", "600150.SH", "SH600150"])
def test_daily_various_symbol_formats(tmp_path, symbol):
    dbp = str(tmp_path / "w160.db")
    _seed(dbp)
    db = MysteryDB(dbp)
    df = watch_service._bars(db, symbol, "daily")
    assert df is not None and len(df) == 10
    assert float(df["close"].iloc[-1]) == 19.0


def test_weekly_direct_and_resample_fallback(tmp_path):
    dbp = str(tmp_path / "w160_w.db")
    _seed(dbp)
    db = MysteryDB(dbp)
    # sh.600150 有独立 weekly 表记录
    w = watch_service._bars(db, "sh600150", "weekly")
    assert w is not None and len(w) == 6
    # sz.000400 无 weekly 记录 → 由 daily 重采样兜底，不再返回 None
    w2 = watch_service._bars(db, "000400.SZ", "weekly")
    assert w2 is not None and len(w2) >= 1


@pytest.mark.parametrize("symbol", ["sh600150", "600150.SH", "000400.SZ"])
@pytest.mark.parametrize("period", ["30m", "60m"])
def test_minute_bars(tmp_path, symbol, period):
    dbp = str(tmp_path / "w160_m.db")
    _seed(dbp)
    db = MysteryDB(dbp)
    df = watch_service._bars(db, symbol, period)
    assert df is not None and len(df) == 8
    assert float(df["close"].iloc[-1]) == 27.0


def test_invalid_period_returns_none(tmp_path):
    db = MysteryDB(str(tmp_path / "w160_x.db"))
    assert watch_service._bars(db, "600150.SH", "1d") is None

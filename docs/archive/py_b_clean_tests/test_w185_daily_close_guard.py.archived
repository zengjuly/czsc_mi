"""W185：盘中分析日K污染根治 · 三层防护测试。

- A：calendar.drop_unclosed_daily 盘中剔除当日bar / 收盘后保留；
     market._cache_online_bars 与 _fetch_from_duckdb 落库前过滤。
- B：scan._ensure_scan_data 新鲜度 SQL 排除 date>latest 的半成品行。
- C：daily_rebuild 盘中拒绝、收盘后直连在线源覆盖当日bar。

所有用例零网络、零生产库：用临时 SQLite + monkeypatch 日历/在线源。
"""
from __future__ import annotations

import os
import sys
from datetime import datetime
from unittest.mock import MagicMock

import pandas as pd
import pytest

HERE = os.path.dirname(__file__)
ROOT = os.path.dirname(HERE)
if ROOT not in sys.path:
    sys.path.insert(0, ROOT)


def _cn_df(dates):
    return pd.DataFrame([
        {'日期': d, '开盘价': 10.0, '最高价': 11.0, '最低价': 9.0,
         '收盘价': 10.5, '成交量': 1000, '成交额': 10500.0}
        for d in dates])


# ---------------------------------------------------------------------------
# A：纯函数日历判定
# ---------------------------------------------------------------------------
def test_is_intraday_before_and_after_close(monkeypatch):
    from mystery.adapters import calendar as cal
    monkeypatch.setattr(cal, 'is_trade_day', lambda now: True)
    assert cal.is_intraday(datetime(2026, 11, 27, 11, 59)) is True
    assert cal.is_intraday(datetime(2026, 11, 27, 15, 29)) is True
    assert cal.is_intraday(datetime(2026, 11, 27, 15, 30)) is False
    assert cal.is_intraday(datetime(2026, 11, 27, 18, 0)) is False


def test_is_intraday_non_trade_day(monkeypatch):
    from mystery.adapters import calendar as cal
    monkeypatch.setattr(cal, 'is_trade_day', lambda now: False)
    assert cal.is_intraday(datetime(2026, 11, 28, 10, 0)) is False


def test_unclosed_daily_date(monkeypatch):
    from mystery.adapters import calendar as cal
    monkeypatch.setattr(cal, 'is_trade_day', lambda now: True)
    assert cal.unclosed_daily_date(datetime(2026, 11, 27, 10, 0)) == '2026-11-27'
    assert cal.unclosed_daily_date(datetime(2026, 11, 27, 16, 0)) is None


def test_drop_unclosed_daily_intraday(monkeypatch):
    from mystery.adapters import calendar as cal
    monkeypatch.setattr(cal, 'is_trade_day', lambda now: True)
    now = datetime(2026, 11, 27, 11, 0)
    df = _cn_df(['2026-11-25', '2026-11-26', '2026-11-27'])
    out = cal.drop_unclosed_daily(df, now=now)
    assert list(out['日期']) == ['2026-11-25', '2026-11-26']


def test_drop_unclosed_daily_after_close(monkeypatch):
    from mystery.adapters import calendar as cal
    monkeypatch.setattr(cal, 'is_trade_day', lambda now: True)
    now = datetime(2026, 11, 27, 18, 0)
    df = _cn_df(['2026-11-26', '2026-11-27'])
    out = cal.drop_unclosed_daily(df, now=now)
    assert list(out['日期']) == ['2026-11-26', '2026-11-27']


def test_drop_unclosed_daily_en_column(monkeypatch):
    from mystery.adapters import calendar as cal
    monkeypatch.setattr(cal, 'is_trade_day', lambda now: True)
    now = datetime(2026, 11, 27, 11, 0)
    df = pd.DataFrame([{'date': '2026-11-27', 'close': 10.0},
                       {'date': '2026-11-26', 'close': 9.0}])
    out = cal.drop_unclosed_daily(df, now=now)
    assert list(out['date']) == ['2026-11-26']


def test_drop_unclosed_daily_no_change_returns_same_obj(monkeypatch):
    from mystery.adapters import calendar as cal
    monkeypatch.setattr(cal, 'is_trade_day', lambda now: True)
    now = datetime(2026, 11, 27, 11, 0)
    df = _cn_df(['2026-11-25', '2026-11-26'])
    out = cal.drop_unclosed_daily(df, now=now)
    assert out is df  # 无当日bar → 零拷贝返回


# ---------------------------------------------------------------------------
# A：market 写入路径过滤
# ---------------------------------------------------------------------------
def _client_no_db(monkeypatch=None):
    from mystery.adapters.market import MarketDataClient
    c = MarketDataClient({})
    c.db = MagicMock()
    return c


def test_cache_online_bars_drops_today_intraday(monkeypatch):
    from mystery.adapters import market as mkt
    from mystery.adapters import calendar as cal
    monkeypatch.setattr(cal, 'is_trade_day', lambda now: True)
    monkeypatch.setattr(cal, 'datetime', type('_DT', (), {'now': staticmethod(
        lambda: datetime(2026, 11, 27, 11, 0))}))
    c = _client_no_db()
    c.fetch_stats = {}
    raw = _cn_df(['2026-11-26', '2026-11-27'])
    c._cache_online_bars('600519.SH', raw, 'tdx_api')
    args = c.db.upsert_kline.call_args
    assert args is not None
    written = args[0][0]
    assert list(written['日期']) == ['2026-11-26']


def test_cache_online_bars_skips_write_when_only_today(monkeypatch):
    from mystery.adapters import calendar as cal
    monkeypatch.setattr(cal, 'is_trade_day', lambda now: True)
    monkeypatch.setattr(cal, 'datetime', type('_DT', (), {'now': staticmethod(
        lambda: datetime(2026, 11, 27, 11, 0))}))
    c = _client_no_db()
    c.fetch_stats = {}
    raw = _cn_df(['2026-11-27'])
    c._cache_online_bars('600519.SH', raw, 'tdx_api')
    c.db.upsert_kline.assert_not_called()


def test_cache_online_bars_after_close_writes_today(monkeypatch):
    from mystery.adapters import calendar as cal
    monkeypatch.setattr(cal, 'is_trade_day', lambda now: True)
    monkeypatch.setattr(cal, 'datetime', type('_DT', (), {'now': staticmethod(
        lambda: datetime(2026, 11, 27, 18, 0))}))
    c = _client_no_db()
    c.fetch_stats = {}
    raw = _cn_df(['2026-11-26', '2026-11-27'])
    c._cache_online_bars('600519.SH', raw, 'tdx_api')
    written = c.db.upsert_kline.call_args[0][0]
    assert list(written['日期']) == ['2026-11-26', '2026-11-27']


# ---------------------------------------------------------------------------
# B：预检新鲜度 SQL 排除 date>latest
# ---------------------------------------------------------------------------
def _make_db(tmp_path):
    from mystery.store import db as dbmod
    return dbmod.MysteryDB(db_path=str(tmp_path / 'k.db'))


def _insert_daily(db, code, dates):
    for d in dates:
        db.upsert_kline(_cn_df([d]), code, 'daily')


def test_precheck_sql_excludes_future_halfbaked_bar(tmp_path):
    """库内混入"今日"半成品（2026-11-27），预检的有效最新日须仍是 11-26。"""
    db = _make_db(tmp_path)
    _insert_daily(db, 'sh.600519', ['2026-11-25', '2026-11-26', '2026-11-27'])
    _insert_daily(db, 'sh.600000', ['2026-11-25', '2026-11-26', '2026-11-27'])

    # 直接验证 scan.py 改写后的 SQL 语义（date<=latest 排除未来/半成品行）
    from mystery.services.scan import _PRECHECK_SQL
    conn = db._connect()
    try:
        row = conn.execute(_PRECHECK_SQL, ('2026-11-26',) * 4).fetchone()
    finally:
        conn.close()
    assert str(row[0]) == '2026-11-26'   # 今日半成品被排除
    assert int(row[1]) == 2              # 覆盖率按 11-26 计
    assert int(row[2]) == 2              # cov_all 同样排除未来行


# ---------------------------------------------------------------------------
# A：sync.py 落库路径（盘中扫描触发的 sync 是主要污染入口）
# ---------------------------------------------------------------------------
def test_sync_batch_presync_drops_today_intraday(monkeypatch):
    from mystery.adapters import calendar as cal
    monkeypatch.setattr(cal, 'is_trade_day', lambda now: True)
    now = datetime(2026, 11, 27, 11, 0)
    df = pd.DataFrame([
        {'thscode': '600519.SH', 'date': '2026-11-26', 'close': 10.0},
        {'thscode': '600519.SH', 'date': '2026-11-27', 'close': 10.5},
    ])
    out = cal.drop_unclosed_daily(df, now=now, date_col='date')
    assert list(out['date']) == ['2026-11-26']


# ---------------------------------------------------------------------------
# C：收盘重建服务
# ---------------------------------------------------------------------------
def test_daily_rebuild_refuses_intraday(monkeypatch):
    from mystery.services import daily_rebuild as dr
    monkeypatch.setattr(dr, '_is_after_close', lambda: False)
    out = dr.rebuild_today_daily(cfg={}, symbols=['600519.SH'])
    assert out['ok'] is False
    assert '盘中拒绝' in out['note']
    assert out['updated'] == 0


def test_daily_rebuild_overwrites_today_bar(tmp_path, monkeypatch):
    from mystery.services import daily_rebuild as dr
    from mystery.store import db as dbmod

    monkeypatch.setattr(dr, '_is_after_close', lambda: True)
    db = dbmod.MysteryDB(db_path=str(tmp_path / 'r.db'))

    svc = MagicMock()
    svc.market.db = db
    svc.market.ths.get_daily.return_value = _cn_df(['2026-11-27'])
    monkeypatch.setattr(dr, 'AnalysisService', lambda cfg: svc)

    # 先写入一条"半成品"当日bar（收盘价 10.5），再用在线定稿（收盘价 10.5，这里只验覆盖动作）
    _insert_daily(db, 'sh.600519', ['2026-11-27'])
    out = dr.rebuild_today_daily(cfg={}, symbols=['600519.SH'], date='2026-11-27')
    assert out['ok'] is True
    assert out['updated'] == 1
    assert out['scanned'] == 1
    got = db.load_kline('sh.600519', 'daily')
    assert len(got) == 1
    assert str(got.iloc[0]['date'])[:10] == '2026-11-27'


def test_daily_rebuild_online_failure_counts_error(tmp_path, monkeypatch):
    from mystery.services import daily_rebuild as dr
    from mystery.store import db as dbmod

    monkeypatch.setattr(dr, '_is_after_close', lambda: True)
    db = dbmod.MysteryDB(db_path=str(tmp_path / 'r.db'))
    svc = MagicMock()
    svc.market.db = db
    svc.market.ths.get_daily.return_value = pd.DataFrame()
    svc.market.tdx_api.get_daily.return_value = pd.DataFrame()
    svc.market.tdx_local.get_daily.return_value = pd.DataFrame()
    monkeypatch.setattr(dr, 'AnalysisService', lambda cfg: svc)

    out = dr.rebuild_today_daily(cfg={}, symbols=['600519.SH'], date='2026-11-27')
    assert out['failed'] == 1
    assert out['updated'] == 0
    assert any('600519' in e for e in out['errors'])


def test_fetch_online_today_uses_wide_range_not_single_day(monkeypatch):
    """回归：fuyao end-ms 单日精确查询漏当日bar，必须回看宽区间。
    ZZ 本地 DuckDB 缺当日才暴露此 bug（O3/O2 被本地短路掩盖）。"""
    from mystery.services import daily_rebuild as dr

    svc = MagicMock()
    calls = {}

    def fake_get_daily(code, start=None, end=None):
        calls['start'] = start
        calls['end'] = end
        # 模拟 fuyao：宽区间能返回含当日的 5 行
        return _cn_df(['2026-11-24', '2026-11-25', '2026-11-26', '2026-11-27'])

    svc.market.ths.get_daily.side_effect = fake_get_daily
    raw, source = dr._fetch_online_today(svc, '600519.SH', '2026-11-27')
    assert source == 'ths_official'
    assert raw is not None and not raw.empty
    # 关键断言：start 早于目标日（回看），而非 start==end==目标日
    assert calls['start'] < '2026-11-27', f"单日查询会漏bar: {calls}"
    assert calls['end'] == '2026-11-27'
    assert '2026-11-27' in set(raw['日期'].astype(str).str[:10])

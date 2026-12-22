"""W183 测试：扫描前统一预检并同步指数/板块，避免逐 worker 重复降级。

关键：_ensure_index_sector_data / sync_major_indexes 内部都是函数级 import，
必须 patch 源头模块（sync / calendar / store.db / adapters.market），patch
本地属性无效（与 test_scan_auto_sync.py 同）。
"""
import sqlite3

import pytest

import mystery.services.scan as scan_mod
import mystery.services.sync as sync_mod


def _make_index_db(tmp_path, db_min='2026-11-25'):
    """造一个含 8 只宽基指数日K的临时库，最新日 = db_min。"""
    db = tmp_path / 'cache.db'
    conn = sqlite3.connect(str(db))
    conn.execute("CREATE TABLE stock_kline_data (code TEXT, period TEXT, date TEXT)")
    from mystery.services.index_analysis import MAJOR_INDEXES
    from mystery.adapters import codes as _codes
    for _, code in MAJOR_INDEXES:
        dbcode = _codes.db_code_of(_codes.normalize_symbol(code))
        conn.execute("INSERT INTO stock_kline_data VALUES (?,?,?)",
                     (dbcode, 'daily', db_min))
    conn.commit()
    conn.close()
    return str(db)


class _FakeDB:
    """只实现 _connect，供 sync_major_indexes 查库内最新日。"""
    def __init__(self, db_path):
        self.db_path = db_path

    def _connect(self):
        return sqlite3.connect(self.db_path)


def test_sync_major_indexes_skip_when_fresh(monkeypatch, tmp_path):
    """8 只指数库内最新日 >= latest → 跳过，不触发任何在线取数。"""
    db = _make_index_db(tmp_path, db_min='2026-11-26')
    import mystery.store.db as db_mod
    monkeypatch.setattr(db_mod, 'MysteryDB', lambda p=None: _FakeDB(db))

    calls = []
    import mystery.adapters.market as market_mod

    class _FakeM:
        def __init__(self):
            self.ths = self

        def get_index_daily(self, *a, **k):
            calls.append((a, k))
            return None

    monkeypatch.setattr(market_mod, 'MarketDataClient', _FakeM)

    out = sync_mod.sync_major_indexes(cfg={'db_path': db}, latest='2026-11-26')
    assert out['skipped'] == out['indexes'] == 8
    assert out['synced'] == 0
    assert calls == []  # 已最新，零在线调用


def test_sync_major_indexes_sync_when_stale(monkeypatch, tmp_path):
    """库内落后 → 逐只在线取数并回写一次（走 ths 通道）。"""
    db = _make_index_db(tmp_path, db_min='2026-11-24')
    import mystery.store.db as db_mod
    monkeypatch.setattr(db_mod, 'MysteryDB', lambda p=None: _FakeDB(db))

    class _FakeDF:
        empty = False

        def __getitem__(self, k):
            return _Col()

    class _Col:
        def max(self):
            return '2026-11-26'

    got = []

    class _FakeM:
        def __init__(self):
            self.ths = self

        def get_index_daily(self, internal, s, e):
            got.append(internal)
            return _FakeDF()

        def _cache_online_bars(self, internal, raw, source):
            assert source == 'ths_official'

    import mystery.adapters.market as market_mod
    monkeypatch.setattr(market_mod, 'MarketDataClient', _FakeM)

    out = sync_mod.sync_major_indexes(cfg={'db_path': db}, latest='2026-11-26')
    assert out['synced'] == 8
    assert len(got) == 8


def test_ensure_index_sector_data_both_fresh(monkeypatch):
    """指数已最新 + 板块已最新 → 均不触发在线/板块同步。"""
    import mystery.services.sync as s

    def fake_major(cfg=None, latest=None, **k):
        return {'note': '已最新', 'db_min': '2026-11-26',
                'synced': 0, 'indexes': 8}

    monkeypatch.setattr(s, 'sync_major_indexes', fake_major)

    class _Conn:
        def execute(self, sql):
            class R:
                def fetchone(self):
                    return ('2026-11-26',)
            return R()

        def close(self):
            pass

    class _DB:
        def __init__(self, p=None):
            pass

        def _connect(self):
            return _Conn()

    import mystery.store.db as db_mod
    monkeypatch.setattr(db_mod, 'MysteryDB', _DB)

    sector_calls = []
    monkeypatch.setattr(s, 'sync_sector_kline',
                        lambda cfg=None, days=15: sector_calls.append(1) or {})

    note = scan_mod._ensure_index_sector_data({}, '2026-11-26')
    assert '已最新' in note
    assert sector_calls == []


def test_ensure_index_sector_data_sector_stale_syncs_once(monkeypatch):
    """板块落后 → 只触发一次 sector 同步。"""
    import mystery.services.sync as s
    monkeypatch.setattr(s, 'sync_major_indexes',
                        lambda cfg=None, latest=None, **k:
                        {'note': '已最新', 'db_min': '2026-11-26'})

    class _Conn:
        def execute(self, sql):
            class R:
                def fetchone(self):
                    return ('2026-11-24',)
            return R()

        def close(self):
            pass

    class _DB:
        def __init__(self, p=None):
            pass

        def _connect(self):
            return _Conn()

    import mystery.store.db as db_mod
    monkeypatch.setattr(db_mod, 'MysteryDB', _DB)

    calls = []
    monkeypatch.setattr(s, 'sync_sector_kline',
                        lambda cfg=None, days=15:
                        calls.append(1) or {'synced': 30, 'failed': 0})

    note = scan_mod._ensure_index_sector_data({}, '2026-11-26')
    assert len(calls) == 1
    assert '板块指数同步' in note

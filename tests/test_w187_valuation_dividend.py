"""W187：批量估值同步 + 股息率独立列测试。

覆盖：
- compute_ttm_dividend：近12个月过滤、未来除权排除、无分红/无价返回 None
- _items：fuyao 扁平/嵌套两种返回展开
- 迁移：新库有 dividend_yield / dividend_per_share 两列
- repo：set_financial/get_financial/get_financials 新列读写与 COALESCE
- 盘中拒绝：sync_valuations 盘中直接拒绝
- 展示层：Excel/Web 取新列（源码文本断言）
- CLI：valuation-sync 子命令已注册
零网络。
"""
from __future__ import annotations

from datetime import datetime, timedelta


# ---------------- TTM 股息率 ----------------

def test_ttm_dividend_basic():
    from mystery.services.valuation_sync import compute_ttm_dividend
    now = datetime(2026, 11, 28)
    ev = [
        {'ex_date_ms': int(datetime(2026, 7, 9).timestamp() * 1000), 'dividend_per_share': 0.45},
        {'ex_date_ms': int(datetime(2025, 7, 6).timestamp() * 1000), 'dividend_per_share': 0.42},  # 超12月
    ]
    y, dps = compute_ttm_dividend(ev, 18.94, now=now)
    assert dps == 0.45
    assert y == round(0.45 / 18.94 * 100, 4)


def test_ttm_dividend_excludes_future_and_multiple_in_window():
    from mystery.services.valuation_sync import compute_ttm_dividend
    now = datetime(2026, 11, 28)
    ev = [
        {'ex_date_ms': int(datetime(2026, 1, 1).timestamp() * 1000), 'dividend_per_share': 0.2},
        {'ex_date_ms': int(datetime(2026, 7, 1).timestamp() * 1000), 'dividend_per_share': 0.3},
        {'ex_date_ms': int(datetime(2027, 1, 1).timestamp() * 1000), 'dividend_per_share': 9.0},  # 未来
    ]
    y, dps = compute_ttm_dividend(ev, 10.0, now=now)
    assert dps == 0.5
    assert y == 5.0


def test_ttm_dividend_no_price_or_no_dividend():
    from mystery.services.valuation_sync import compute_ttm_dividend
    now = datetime(2026, 11, 28)
    ev = [{'ex_date_ms': int(datetime(2026, 7, 1).timestamp() * 1000), 'dividend_per_share': 0.3}]
    assert compute_ttm_dividend(ev, 0, now=now) == (None, 0.3)
    assert compute_ttm_dividend(ev, None, now=now) == (None, 0.3)
    assert compute_ttm_dividend([], 10.0, now=now) == (None, None)


def test_items_flat_and_nested():
    from mystery.services.valuation_sync import _items
    flat = [{'thscode': '600872.SH', 'pe_ttm': 19.0}]
    nested = [{'timestamp': 1, 'item': [{'thscode': '000001.SZ', 'pe_ttm': 5.0}]}]
    assert _items(flat)[0]['thscode'] == '600872.SH'
    assert _items(nested)[0]['thscode'] == '000001.SZ'
    assert _items([]) == []


# ---------------- 迁移 + repo ----------------

def test_migration_adds_dividend_columns(tmp_path):
    from mystery.store.db import MysteryDB
    import sqlite3
    db_path = str(tmp_path / 'fresh.db')
    MysteryDB(db_path)
    conn = sqlite3.connect(db_path)
    try:
        cols = {r[1] for r in conn.execute('PRAGMA table_info(stock_financial_data)')}
    finally:
        conn.close()
    assert 'dividend_yield' in cols
    assert 'dividend_per_share' in cols


def test_repo_set_get_financial_dividend_columns(tmp_path):
    from mystery.store.db import MysteryDB
    db = MysteryDB(db_path=str(tmp_path / 'fin.db'))
    db.set_financial('600872.SH', '2026-3', pe=19.0, pb=2.5,
                     dividend_yield=2.3762, dividend_per_share=0.45)
    fin = db.get_financial('600872.SH')
    assert fin['dividend_yield'] == 2.3762
    assert fin['dividend_per_share'] == 0.45
    # COALESCE：只更新估值，股息列不被洗掉
    db.set_financial('600872.SH', '2026-3', pe=20.0)
    fin2 = db.get_financial('600872.SH')
    assert fin2['PE'] == 20.0  # get_financial 返回大写键
    assert fin2['dividend_yield'] == 2.3762
    assert fin2['dividend_per_share'] == 0.45
    # 批量读取同样带新列
    many = db.get_financials(['600872.SH'])
    assert many['sh.600872']['dividend_yield'] == 2.3762


# ---------------- 盘中拒绝 ----------------

def test_sync_refuses_intraday():
    from mystery.services import valuation_sync as vs
    orig = vs._is_after_close
    vs._is_after_close = lambda now=None: False
    try:
        out = vs.sync_valuations(force=False)
        assert out['ok'] is False
        assert '盘中拒绝' in out['note']
        assert out['scanned'] == 0
    finally:
        vs._is_after_close = orig


# ---------------- 展示层 / CLI ----------------

def test_excel_uses_new_dividend_column():
    import pathlib
    root = pathlib.Path(__file__).resolve().parents[1]
    src = (root / 'mystery' / 'apps' / 'reports' / 'excel_report.py').read_text(encoding='utf-8')
    assert '("股息率%", fin.get("dividend_yield"))' in src
    assert '("每股股息(元)", fin.get("dividend_per_share"))' in src
    # 汇总表列也要有（用户主要看汇总表）
    assert '("dividend_yield", "股息率%")' in src
    assert '"dividend_yield": fin.get("dividend_yield")' in src
    assert 'fin.get("divid_cash")' not in src


def test_web_uses_new_dividend_column():
    import pathlib
    root = pathlib.Path(__file__).resolve().parents[1]
    src = (root / 'mystery' / 'apps' / 'web' / 'views' / 'stock.py').read_text(encoding='utf-8')
    assert "fin.get('dividend_yield')" in src
    assert "fin.get('dividend_per_share')" in src
    assert "_fmt(fin.get('divid_cash'))" not in src


def test_refresh_cached_financial_fills_dividend():
    """W187c：旧缓存 payload 缺股息率时，按当前库补齐，且不覆盖已有值。"""
    from mystery.services.analyze import refresh_cached_financial
    db = type("DB", (), {'get_financial': lambda self, s: {
        'PE': 19.0, 'PB': 2.5, 'dividend_yield': 2.3759,
        'dividend_per_share': 0.45, 'report_date': '2026-3'}})()
    fin = {'PE': 18.0, 'roe': 6.2, 'report_date': '2026-1'}  # 旧缓存结构
    out = refresh_cached_financial(fin, db, '600872.SH')
    assert out['dividend_yield'] == 2.3759
    assert out['dividend_per_share'] == 0.45
    assert out['PE'] == 18.0  # 已有值不覆盖
    assert out['roe'] == 6.2


def test_refresh_cached_financial_db_failure_keeps_fin():
    from mystery.services.analyze import refresh_cached_financial
    db = type("DB", (), {'get_financial': lambda self, s: (_ for _ in ()).throw(RuntimeError('off'))})()
    fin = {'PE': 18.0}
    assert refresh_cached_financial(fin, db, '600872.SH') == {'PE': 18.0}


def test_cli_subcommand_registered():
    import pathlib
    root = pathlib.Path(__file__).resolve().parents[1]
    src = (root / 'mystery' / 'apps' / 'cli.py').read_text(encoding='utf-8')
    assert 'valuation-sync' in src
    assert '_cmd_valuation_sync' in src

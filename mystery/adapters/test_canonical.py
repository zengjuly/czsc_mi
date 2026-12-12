"""canonical.py 单测：归一编码 <-> 各 adapter 格式往返一致。"""
from __future__ import annotations

import pytest

from .canonical import (
    parse, CanonicalCode, canonical_key,
    KIND_STOCK, KIND_INDEX, KIND_SECTOR, SRC_TDX, SRC_THS,
)


# ---------- 股票：12 种输入写法归一到同一 key ----------
@pytest.mark.parametrize("raw", [
    "600519.SH", "sh.600519", "sh600519", "SH600519", "600519",
    "STOCK.SH.600519",
])
def test_stock_inputs_same_key(raw):
    c = parse(raw)
    assert c.kind == KIND_STOCK
    assert c.exchange == "SH"
    assert c.digits == "600519"
    assert c.key() == "STOCK.SH.600519"


def test_stock_all_adapter_formats():
    c = parse("600519.SH")
    assert c.to_internal() == "600519.SH"
    assert c.to_db() == "sh.600519"
    assert c.to_macd() == "600519.SH"
    assert c.to_tdx_api() == "SH600519"
    assert c.to_tdx_local() == "sh600519"
    assert c.to_ths() == "600519.SH"
    assert c.to_frontend() == "600519.SH"


# ---------- 关键解歧义：000001.SH 指数 vs 000001.SZ 股票 ----------
def test_disambiguation_000001():
    idx = parse("000001.SH")
    stk = parse("000001.SZ")
    assert idx.kind == KIND_INDEX and idx.key() == "INDEX.SH.000001"
    assert stk.kind == KIND_STOCK and stk.key() == "STOCK.SZ.000001"
    assert idx.to_frontend() == "sh.000001"
    assert stk.to_frontend() == "000001.SZ"
    # 显式 key 可无损回解析
    assert parse(idx.key()).key() == idx.key()
    assert parse(stk.key()).key() == stk.key()


# ---------- 指数段 ----------
@pytest.mark.parametrize("raw,exch", [
    ("sh.000001", "SH"), ("000300.SH", "SH"),
    ("399001.SZ", "SZ"), ("399006", "SZ"),
])
def test_index_kind(raw, exch):
    c = parse(raw)
    assert c.kind == KIND_INDEX
    assert c.exchange == exch


# ---------- ETF 按股票处理，交易所推断 ----------
def test_etf_as_stock():
    assert parse("513130").to_macd() == "513130.SH"
    assert parse("159742").to_macd() == "159742.SZ"
    assert parse("513130.SH").key() == "STOCK.SH.513130"


# ---------- 北交所 ----------
def test_bj():
    c = parse("bj920002")
    assert c.exchange == "BJ" and c.is_bj()
    assert c.to_db() == "bj.920002"
    assert c.to_tdx_api() == "BJ920002"


def test_old_third_board_rejected():
    with pytest.raises(ValueError):
        parse("400001")
    assert parse("sh400001").to_db() == "sh.400001"


# ---------- 板块：tdx / ths 体系 ----------
def test_sector_tdx():
    for raw in ["tdx_880360", "880360", "880360.TI", "SECTOR.TDX.880360", "SECTOR.SH.TDX.880360"]:
        c = parse(raw, kind="sector") if raw == "880360" else parse(raw)
        assert c.kind == KIND_SECTOR
        assert c.source == SRC_TDX
        assert c.to_db() == "tdx_880360"
        assert c.to_frontend() == "tdx_880360"
        assert c.key() == "SECTOR.SH.TDX.880360"


def test_sector_ths():
    c = parse("ths_886015")
    assert c.kind == KIND_SECTOR and c.source == SRC_THS
    assert c.to_db() == "ths_886015"
    assert c.to_ths() == "886015.TI"
    assert parse("886015.TI").to_db() == "ths_886015"


def test_sector_explicit_kind_disambiguates():
    # 纯 886015 若不当 sector 会推成 SZ 股票；显式 kind=sector 归一
    assert parse("886015", kind="sector").key() == "SECTOR.SH.THS.886015"


# ---------- 往返：所有格式 -> key -> CanonicalCode -> 各格式 ----------
def test_roundtrip_keys():
    for raw in ["600519.SH", "000001.SH", "000001.SZ", "513130",
                "tdx_880360", "ths_886015", "bj920002"]:
        c = parse(raw)
        assert parse(c.key()).key() == c.key()
        assert parse(c.to_db(), kind=c.kind).key() == c.key()


# ---------- codes.py 向后兼容 ----------
def test_codes_compat():
    from . import codes
    assert codes.normalize_symbol("sh600519") == "600519.SH"
    assert codes.normalize_symbol("600519") == "600519.SH"
    assert codes.to_tdx_api("600519.SH") == "SH600519"
    assert codes.to_tdx_local("600519.SH") == "sh600519"
    assert codes.db_code_of("600519.SH") == "sh.600519"
    assert codes.exchange_of("sh.600519") == "SH"
    assert codes.is_bj_stock("920002") is True
    assert codes.is_bj_stock("600519") is False
    assert codes.canonical_key("600519.SH") == "STOCK.SH.600519"
    assert codes.sector_db_code("880360") == "tdx_880360"
    assert codes.sector_ti_code("886015") == "886015.TI"


def test_canonical_key_convenience():
    assert canonical_key("sh.600519") == "STOCK.SH.600519"
    assert canonical_key("000001.SH") == "INDEX.SH.000001"
    assert canonical_key("880360", kind="sector") == "SECTOR.SH.TDX.880360"

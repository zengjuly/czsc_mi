"""mystery.adapters.codes — 代码 / 周期 / 复权归一（纯函数）。

内部统一代码格式：600519.SH（沪深）；周期：1d / 1w / 1M。

W572 起：股票代码归一全部委托给 :mod:`mystery.adapters.canonical`（唯一真相源），
本模块保留原有函数签名以兼容既有调用方；行为等价，但编码规则只在一处维护。
板块/指数编码的新能力请直接用 canonical.parse() / CanonicalCode。
"""
from __future__ import annotations

from .canonical import parse as _parse, CanonicalCode


def normalize_symbol(symbol: str) -> str:
    """sh600519 / 600519.SH / SH600519 / sh.600519 / 600519 / bj920002 → 600519.SH/920002.BJ"""
    return _parse(symbol).to_internal()


def canonical(code: str, kind: str | None = None) -> CanonicalCode:
    """W572 新入口：任意编码 -> 归一编码值对象（kind 可消歧 stock/index/sector）。"""
    return _parse(code, kind=kind)


def canonical_key(code: str, kind: str | None = None) -> str:
    """任意编码 -> 归一键 STOCK.SH.600519 / INDEX.SH.000001 / SECTOR.SH.TDX.880360。"""
    return _parse(code, kind=kind).key()


def is_bj_stock(symbol: str) -> bool:
    """判断是否北交所代码（920xxx）。"""
    try:
        return _parse(symbol).is_bj()
    except ValueError:
        return False


def to_ths(symbol: str) -> str:
    """给扶摇：600519.SH"""
    return _parse(symbol).to_ths()


def to_tdx_api(symbol: str) -> str:
    """给 tdx-api：SH600519"""
    return _parse(symbol).to_tdx_api()


def to_tdx_local(symbol: str) -> str:
    """给 tdx 本地：sh600519"""
    return _parse(symbol).to_tdx_local()


def db_code_of(symbol: str) -> str:
    """内部代码 600519.SH → 本地库格式 sh.600519。"""
    return _parse(symbol).to_db()


def exchange_of(symbol: str) -> str:
    return _parse(symbol).exchange


def to_sector_canonical(sector_code: str) -> CanonicalCode:
    """任意板块编码 -> 归一板块编码（体系 tdx/ths 自动识别）。"""
    return _parse(sector_code, kind="sector")


def sector_db_code(sector_code: str) -> str:
    """板块编码 -> sector_kline 存储格式 tdx_880360 / ths_886015。"""
    return _parse(sector_code, kind="sector").to_db()


def sector_ti_code(sector_code: str) -> str:
    """板块编码 -> stock_sector_rel 存储格式 880360.TI。"""
    return _parse(sector_code, kind="sector").to_ths()


def normalize_freq(freq: str) -> str:
    f = str(freq).strip().lower()
    if f in ("1d", "daily", "日线", "日k", "d"): return "1d"
    if f in ("1w", "weekly", "周线", "周k", "w"): return "1w"
    if f in ("1m", "1M", "monthly", "月线", "月k", "M"): return "1M"
    raise ValueError(f"无法识别周期: {freq!r}")


def normalize_adjust(adjust: str) -> str:
    a = str(adjust or "").strip().lower()
    return {"qfq": "qfq", "前复权": "qfq", "hfq": "hfq", "后复权": "hfq",
            "none": "none", "": "none"}.get(a, a)

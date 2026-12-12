"""mystery.adapters.canonical — 归一化证券编码（唯一真相源，纯函数）。

设计目标
========
历史上每个行情源/存储层各用一套编码格式，同一个标的在不同接口里写法不同，
由此反复产生"错码/空名/查不到"类 bug。本模块定义一套**归一编码 (CanonicalCode)**：

    kind     资产类别：stock(股票) / index(指数) / sector(板块) / etf(ETF，按 stock 处理)
    exchange 交易所：SH / SZ / BJ
    digits   6 位纯数字代码
    source   板块体系：tdx(通达信) / ths(同花顺)；股票/指数为空

归一键（TDX 风格，显式带类别，彻底消除 000001.SH 指数 vs 000001.SZ 股票的歧义）::

    STOCK.SH.600519
    INDEX.SH.000001
    SECTOR.TDX.880360
    SECTOR.THS.886015

所有 adapter 只在**边界**做 归一编码 <-> adapter 编码 的转换，内部逻辑一律用归一键。

对外能力
========
- ``parse(code, kind=None)``：从任意已知格式解析出 CanonicalCode（自动识别类别/交易所/体系）
- ``CanonicalCode.key()``：归一键
- ``to_db() / to_macd() / to_tdx_api() / to_tdx_local() / to_ths() / to_frontend()``：转各 adapter 格式

本模块与 Rust ``mystery-core/src/canonical_code.rs`` 逐条对齐，行为等价。
"""
from __future__ import annotations

from dataclasses import dataclass
import re

KIND_STOCK = "stock"
KIND_INDEX = "index"
KIND_SECTOR = "sector"

SRC_TDX = "tdx"
SRC_THS = "ths"

# 显式类别的归一键：STOCK.SH.600519 / INDEX.SH.000001
# 板块两种写法均接受：SECTOR.SH.TDX.880360（含交易所）/ SECTOR.TDX.880360（省略交易所）
_KEY_RE = re.compile(r"^(STOCK|INDEX)\.(SH|SZ|BJ)\.(\d{6})$", re.I)
_SECTOR_KEY_RE = re.compile(r"^SECTOR\.(?:(SH|SZ|BJ)\.)?(TDX|THS)\.(\d{6})$", re.I)
# 板块带体系前缀：tdx_880360 / ths_886015
_SECTOR_PREFIX_RE = re.compile(r"^(tdx|ths)_(\d{6})$", re.I)
# 板块 .TI 后缀：886015.TI（同花顺成分表）
_TI_RE = re.compile(r"^(\d{6})\.TI$", re.I)
# 内部/展示格式：600519.SH
_DOT_EXCH_RE = re.compile(r"^(\d{6})\.(SH|SZ|BJ)$", re.I)
# 库内格式：sh.600519 / sz.000001
_EXCH_DOT_RE = re.compile(r"^(sh|sz|bj)\.(\d{6})$", re.I)
# tdx-local：sh600519 / tdx-api：SH600519
_PREFIX6_RE = re.compile(r"^(sh|sz|bj)(\d{6})$", re.I)
# 纯 6 位
_DIGITS6_RE = re.compile(r"^(\d{6})$")

# 上证指数段（000xxx 中常见宽基/主题指数），深证指数段 399xxx
_SH_INDEX_PREFIXES = ("000",)
_SZ_INDEX_PREFIXES = ("399",)
# 通达信行业板块 880xxx；同花顺行业/概念 881xxx/884xxx/885xxx/886xxx/887xxx
# （对齐 Rust native_sector.rs：881/884 是同花顺一级/细分行业，tdx_ 前缀才是通达信）
_TDX_SECTOR_PREFIXES = ("880",)
_THS_SECTOR_PREFIXES = ("881", "884", "885", "886", "887")


def _infer_exchange(digits: str) -> str:
    """无交易所信息时按 A 股代码段推断（对齐 codes.normalize_symbol）。"""
    if digits.startswith(("400", "410", "420")):
        raise ValueError(f"老三板代码 {digits!r} 需带交易所前缀")
    if digits.startswith(("43", "83", "87", "92")):
        return "BJ"
    if digits[0] in "569":
        return "SH"
    return "SZ"


def _infer_kind(digits: str, exchange: str) -> str:
    """按代码段+交易所推断资产类别。显式 kind 优先于本推断。"""
    if exchange == "SH" and digits.startswith(_SH_INDEX_PREFIXES):
        return KIND_INDEX
    if exchange == "SZ" and digits.startswith(_SZ_INDEX_PREFIXES):
        return KIND_INDEX
    return KIND_STOCK


def _infer_sector_source(digits: str) -> str:
    if digits.startswith(_TDX_SECTOR_PREFIXES):
        return SRC_TDX
    if digits.startswith(_THS_SECTOR_PREFIXES):
        return SRC_THS
    return SRC_TDX  # 未知板块段默认归入通达信（当前生产仅保留通达信行业板块）


@dataclass(frozen=True)
class CanonicalCode:
    """归一编码值对象。请用 parse() 构造，不要直接填字段。"""
    kind: str
    exchange: str
    digits: str
    source: str = ""

    def key(self) -> str:
        """归一键（TDX 风格，显式带类别）。板块带体系段。"""
        if self.kind == KIND_SECTOR:
            return f"SECTOR.{self.exchange}.{self.source.upper()}.{self.digits}"
        return f"{self.kind.upper()}.{self.exchange}.{self.digits}"

    # ---- 各 adapter / 存储格式输出 ----
    def to_internal(self) -> str:
        """内部展示格式：股票/指数/ETF -> 600519.SH；板块 -> tdx_880360。"""
        if self.kind == KIND_SECTOR:
            return f"{self.source}_{self.digits}"
        return f"{self.digits}.{self.exchange}"

    def to_db(self) -> str:
        """mystery_cache.db 存储格式：股票/指数 sh.600519；板块 tdx_880360 / ths_886015。"""
        if self.kind == KIND_SECTOR:
            return f"{self.source}_{self.digits}"
        return f"{self.exchange.lower()}.{self.digits}"

    def to_macd(self) -> str:
        """macd_state 存储格式：600519.SH（指数/ETF 同，板块无分钟 MACD）。"""
        return f"{self.digits}.{self.exchange}"

    def to_tdx_api(self) -> str:
        """tdx-api：SH600519（板块无此接口）。"""
        return f"{self.exchange}{self.digits}"

    def to_tdx_local(self) -> str:
        """tdx 本地 .day：sh600519。"""
        return f"{self.exchange.lower()}{self.digits}"

    def to_ths(self) -> str:
        """同花顺扶摇：股票 600519.SH；板块指数 886015.TI。"""
        if self.kind == KIND_SECTOR:
            return f"{self.digits}.TI"
        return f"{self.digits}.{self.exchange}"

    def to_frontend(self) -> str:
        """前端展示：指数 sh.000001；ETF/股票纯代码或 600519.SH；板块 tdx_880360。"""
        if self.kind == KIND_SECTOR:
            return f"{self.source}_{self.digits}"
        if self.kind == KIND_INDEX:
            return f"{self.exchange.lower()}.{self.digits}"
        return f"{self.digits}.{self.exchange}"

    def is_bj(self) -> bool:
        return self.exchange == "BJ"


def parse(code: str, kind: str | None = None) -> CanonicalCode:
    """从任意已知编码格式解析为 CanonicalCode。

    ``kind`` 可显式指定（'stock'/'index'/'sector'）以消歧；否则按代码段与格式自动推断。
    支持的输入：归一键、tdx_/ths_ 板块、886015.TI、600519.SH、sh.600519、
    SH600519、sh600519、600519 纯数字。
    """
    s = str(code).strip()
    if not s:
        raise ValueError("空编码")

    # 1) 归一键（最高优先级，显式类别）
    m = _SECTOR_KEY_RE.match(s)
    if m:
        ex, src, digits = m.group(1) or "SH", m.group(2).lower(), m.group(3)
        return CanonicalCode(KIND_SECTOR, ex.upper(), digits, src)
    m = _KEY_RE.match(s)
    if m:
        k, ex, digits = m.group(1).lower(), m.group(2).upper(), m.group(3)
        return CanonicalCode(k, ex, digits, "")

    # 2) 板块体系前缀 tdx_880360 / ths_886015
    m = _SECTOR_PREFIX_RE.match(s)
    if m:
        return CanonicalCode(KIND_SECTOR, "SH", m.group(2), m.group(1).lower())

    # 3) 板块 .TI 后缀
    m = _TI_RE.match(s)
    if m:
        digits = m.group(1)
        return CanonicalCode(KIND_SECTOR, "SH", digits, _infer_sector_source(digits))

    # 4) 显式 kind=sector 的裸代码/其它格式
    if kind == KIND_SECTOR:
        digits = _digits_of(s)
        return CanonicalCode(KIND_SECTOR, "SH", digits, _infer_sector_source(digits))

    # 5) 内部/展示 600519.SH
    m = _DOT_EXCH_RE.match(s)
    if m:
        digits, ex = m.group(1), m.group(2).upper()
        k = kind or _infer_kind(digits, ex)
        return CanonicalCode(k, ex, digits, _infer_sector_source(digits) if k == KIND_SECTOR else "")

    # 6) 库内 sh.600519
    m = _EXCH_DOT_RE.match(s)
    if m:
        ex, digits = m.group(1).upper(), m.group(2)
        k = kind or _infer_kind(digits, ex)
        return CanonicalCode(k, ex, digits, _infer_sector_source(digits) if k == KIND_SECTOR else "")

    # 7) 前缀6位 sh600519 / SH600519
    m = _PREFIX6_RE.match(s)
    if m:
        ex, digits = m.group(1).upper(), m.group(2)
        k = kind or _infer_kind(digits, ex)
        return CanonicalCode(k, ex, digits, _infer_sector_source(digits) if k == KIND_SECTOR else "")

    # 8) 纯 6 位
    m = _DIGITS6_RE.match(s)
    if m:
        digits = m.group(1)
        if kind == KIND_SECTOR or digits.startswith(_TDX_SECTOR_PREFIXES + _THS_SECTOR_PREFIXES):
            return CanonicalCode(KIND_SECTOR, "SH", digits, _infer_sector_source(digits))
        ex = _infer_exchange(digits)
        k = kind or _infer_kind(digits, ex)
        return CanonicalCode(k, ex, digits, "")

    raise ValueError(f"无法识别的编码: {code!r}")


def _digits_of(s: str) -> str:
    m = re.search(r"(\d{6})", s)
    if not m:
        raise ValueError(f"编码中找不到 6 位数字: {s!r}")
    return m.group(1)


def canonical_key(code: str, kind: str | None = None) -> str:
    """便捷函数：任意编码 -> 归一键。"""
    return parse(code, kind=kind).key()

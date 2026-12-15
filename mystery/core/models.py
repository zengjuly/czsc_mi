"""mystery/core/models.py — 跨层数据模型（零 IO，禁止 import czsc / 数据客户端）。

约定：
- 字段名保持稳定，Web / Excel / 扫描 / CLI 全部消费这些模型。
- to_dict() 保证 JSON 可序列化（datetime/date → iso 字符串，NaN → None）。
- core 层禁止 import czsc 与任何数据客户端。
"""
from __future__ import annotations

import datetime as dt
import math
from dataclasses import asdict, dataclass, field
from typing import Any, Dict, List, Optional, Union

# 周期归一值
FREQ_1D = "1d"
FREQ_1W = "1w"
FREQ_1M = "1M"

RULE_VER = "mystery-1.22.30-compat-patgate"  # W41：缺口最小幅度闸门(patterns_adv.detect_gap)修复过灵敏，须失效旧缓存
# 010.md 6C：混合分路径（结构开+分开关）的新 S_chan 规则口径
RULE_VER_CHAN = "mystery-0.10.0-chan"


def _clean(v: Any) -> Any:
    """递归清洗：datetime/date → iso；numpy 标量 → python 标量；NaN/Inf → None。"""
    if v is None or isinstance(v, (str, bool)):
        return v
    if isinstance(v, (dt.datetime, dt.date)):
        return v.isoformat()
    if isinstance(v, (int, float)):
        if isinstance(v, float) and (math.isnan(v) or math.isinf(v)):
            return None
        return v
    if isinstance(v, dict):
        return {k: _clean(x) for k, x in v.items()}
    if isinstance(v, (list, tuple)):
        return [_clean(x) for x in v]
    # numpy 标量（np.float64 / np.int64 …）
    if hasattr(v, "item"):
        try:
            return _clean(v.item())
        except Exception:
            pass
    try:
        return float(v)
    except Exception:
        return str(v)


def _todict(obj: Any) -> Dict[str, Any]:
    return _clean(asdict(obj))


@dataclass
class Bar:
    """一根 K 线。dt 可为 datetime 或 iso 字符串。"""
    dt: Union[dt.datetime, str]
    open: float
    high: float
    low: float
    close: float
    volume: float = 0.0
    amount: float = 0.0
    turnover: Optional[float] = None  # 换手率(%)；None=无有效值（治理口径 (0,80) 之外无效，禁止用 0 冒充缺失）
    pct_chg: float = 0.0        # 涨跌幅(%)

    def to_dict(self) -> Dict[str, Any]:
        return _todict(self)


@dataclass
class BarSeries:
    """归一化后的 K 线序列。adjust 锁定一种复权（如 qfq）。"""
    symbol: str                 # 内部代码 600519.SH
    freq: str                   # "1d" | "1w" | "1M"
    adjust: str = "qfq"
    bars: List[Bar] = field(default_factory=list)
    source: str = ""            # ths_official / tdx_api / tdx_local / db

    def to_dict(self) -> Dict[str, Any]:
        return _todict(self)


@dataclass
class ChanBi:
    """缠论笔。"""
    direction: str              # "up" | "down"
    sdt: str                    # 起点日期 iso
    edt: str                    # 终点日期 iso
    high: float
    low: float
    confirmed: bool = True

    def to_dict(self) -> Dict[str, Any]:
        return _todict(self)


@dataclass
class ChanZs:
    """缠论中枢。"""
    zg: float
    zd: float
    gg: float
    dd: float
    sdt: str
    edt: str
    n_bi: int = 0
    finished: bool = False

    def to_dict(self) -> Dict[str, Any]:
        return _todict(self)


@dataclass
class ChanStructure:
    """单周期缠论结构摘要（只含展示所需字段，不携带 czsc 内部对象）。"""
    freq: str
    n_fx: int = 0
    bis: List[ChanBi] = field(default_factory=list)
    zss: List[ChanZs] = field(default_factory=list)
    last_bi_dir: str = ""       # "up" | "down" | ""
    last_bi_confirmed: bool = False
    in_zs: bool = False         # 当前是否位于中枢内（时间口径，保留兼容 1.22.30 分关行为）
    engine: str = "czsc"
    engine_ver: str = ""
    # ---- 阶段6A（010.md）：结构摘要加深，只展示不进分（默认全空，老缓存兼容）----
    zs_position: str = ""       # 现价相对末中枢：below | in | above（价格口径，close vs zd/zg）
    leave_zs: str = ""          # 离开末中枢方向：up | down | ""（末笔方向 + 价出 zg/zd）
    bi_stretch: Optional[float] = None   # 末笔幅度 / 末中枢高度（None=不可算）
    n_zs: int = 0               # 中枢个数（=len(zss)，直接暴露）
    last_zs_finished: bool = False       # 末中枢是否完成
    bs_flag: str = ""           # czsc 买卖点标签（一买/二买/三买）；6A 恒空，6C 门控生成
    divergence: str = ""        # czsc 背驰标签（top|bottom）；6A 恒空，6C 门控生成

    def to_dict(self) -> Dict[str, Any]:
        return _todict(self)


@dataclass
class MarketContext:
    """市场上下文：指数行情 + 行业 + 财务。"""
    index_bars: Optional[BarSeries] = None
    industry_name: str = "未知"
    industry_score: Optional[float] = None    # 0~25，>12.5 向上
    industry_up: Optional[bool] = None        # 行业趋势
    financial: Dict[str, Any] = field(default_factory=dict)

    def to_dict(self) -> Dict[str, Any]:
        return _todict(self)


@dataclass
class MysteryBreakdown:
    """Mystery 规则明细（dict 结构对齐 stock_analyzer 旧报告键）。"""
    signal: Dict[str, Any] = field(default_factory=dict)      # 综合信号（含 综合评分/操作建议）
    resonance: Dict[str, Any] = field(default_factory=dict)   # 三振共振
    main_wave: Dict[str, Any] = field(default_factory=dict)   # 主升浪
    platform: Dict[str, Any] = field(default_factory=dict)    # 平台突破
    vap_atr: Dict[str, Any] = field(default_factory=dict)     # 自适应 VAP-ATR 平台
    patterns: Dict[str, Any] = field(default_factory=dict)    # 形态识别
    checklist8: Dict[str, Any] = field(default_factory=dict)  # 主升浪8项
    technical: Dict[str, Any] = field(default_factory=dict)   # W5 技术面明细快照（均线排列/破五反五/量价/筹码/换手率/多周期，仅展示）
    stage: Dict[str, Any] = field(default_factory=dict)        # 阶段识别+突破质量（吸筹/洗盘/拉升/派发 + 回踩确认/假突破）

    def to_dict(self) -> Dict[str, Any]:
        return _todict(self)


@dataclass
class AnalysisResult:
    """唯一分析入口的产出。to_dict() 必须 JSON 可序列化。"""
    symbol: str                 # 600519.SH
    name: str = ""
    trade_date: str = ""        # 最新交易日 iso
    price: Optional[float] = None
    score: Optional[float] = None
    advice: str = ""
    true_resonance: bool = False
    turnover_20: Optional[float] = None   # 近20日均换手率(%)，顶层扁平字段（chip_low 判据）
    high_120: Optional[float] = None      # 近120根日K最高价（chip_low 低位门闩判据）
    mystery: MysteryBreakdown = field(default_factory=MysteryBreakdown)
    chan: Dict[str, ChanStructure] = field(default_factory=dict)  # freq -> ChanStructure
    sector: Dict[str, Any] = field(default_factory=dict)
    financial: Dict[str, Any] = field(default_factory=dict)
    rule_ver: str = RULE_VER
    czsc_ver: str = ""
    bars_fingerprint: str = ""  # W33：日K指纹前8位（诊断「扫描 vs 详情不一致」用）
    data_source: str = ""       # W33：日K来源 db/ths_official/tdx_api/tdx_local
    candlestick: Dict[str, Any] = field(default_factory=dict)  # W82：典型K线组合形态（日/周独立，仅展示）
    macd: Dict[str, Any] = field(default_factory=dict)  # W103：30/60分钟MACD状态（仅展示，不进评分；开关控制）
    ma_cross: Dict[str, Any] = field(default_factory=dict)  # W574：30/60分钟MA5/MA10金叉死叉（现算展示，不进评分；口径恒定）
    above_5w: Optional[bool] = None  # W139：是否站上5周均线(MA5周)，仅展示不进评分

    def to_dict(self) -> Dict[str, Any]:
        return _todict(self)

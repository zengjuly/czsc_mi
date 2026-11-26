"""mystery.core.yearline_wave — 250 日线（年线）主升浪战法（纯规则、零 IO）。

定位（与 wave3 完全平行）
--------------------------------
本模块是**独立的交易过滤与风控规则**，不是第二套计分：

- 不产出、不修改 ``AnalysisResult.score``，不读取数据库、不联网、不 import czsc；
- 输入只有归一 K 线记录（``BarSeries.to_dict()['bars']`` 或等价 dict 列表），
  输出纯 dict（JSON 可序列化），供 CLI / 回测 / Web / Excel 消费；
- 唯一计分入口 ``analyze_one_stock()`` 不变，本策略与它**并行、互不覆盖**。

战法口径（六字诀：平·粘·翘·穿·踩·涨）
--------------------------------
依据《250日均线启动主升浪策略》《250 日线主升浪：平·粘·翘·穿·踩·涨》：

1. 平：MA250 长期走平（60 日变动 ≤ 1%，且不再明显下行），现价处历史底部区；
2. 粘：MA5/10/20/25/30/60 逐渐靠拢（离散度 ≤ 5%，持续 ≥ 5 日）；
3. 翘：MA5 向上拐头（MA5[t] > MA5[t-5] 且 MA5 > MA10）；
4. 穿：**MA5 上穿 MA250（均线上穿，股价上穿不算）**，收盘站上年线、放量配合；
   上穿 MA25 为软条件（文档一要求、文档二未强制 → 软偏好）；
5. 踩：突破后回踩年线获支撑（10 日内最低触及 MA250×1.02，收盘收回 ≥ MA250×0.98）；
6. 涨：回踩确认后再度放量上涨。

四前置条件：年线走平 / 下方均线为支撑 / 短均线多头粘合 / MA5 上穿 MA250。
五阶段：①底部震荡 ②年线走平 ③均线粘合翘头 ④突破回踩确认 ⑤主升浪多头排列。

风控（用户确认口径）
--------------------------------
有效跌破 = 收盘价相对 MA250 破线幅度 ≥ 3%（STOP_BREAK）
          或 连续 3 个交易日收盘价低于 MA250（STOP_CONSEC_DAYS）。
触发即退出，接受亏损、绝不恋战。

参数全部外置
--------------------------------
``DEFAULTS`` 为全部可调参数的唯一代码默认；``PARAM_FIELDS`` 为 Web 参数页元数据
（单一来源）。调用方传入 ``params`` 稀疏 dict 覆盖任意键，``context`` 注入市值/
股价等运行时数据。参数可经 runtime_settings 覆盖层由网页热更新（W177+ 范式）。

免责声明：六字诀是定性描述，以下阈值只是交易过滤规则，不代表必然出现主升浪；
历史成功案例存在幸存者偏差，实际应用必须经过历史回测和模拟交易验证。
"""
from __future__ import annotations

import math
from typing import Any, Dict, List, Optional, Sequence, Tuple

# ---------------------------------------------------------------------------
# 展示层必须原样带出的免责声明 / 口诀 / 阶段
# ---------------------------------------------------------------------------

DISCLAIMER = (
    "注意：平·粘·翘·穿·踩·涨是定性观察口诀，以上阈值只是交易过滤规则，"
    "不代表必然出现主升浪。历史成功案例存在幸存者偏差，实际应用必须经过"
    "历史回测和模拟交易验证。"
)
MOTTO = "长期筑底、250走平；均线粘合、短线拐头；五线上穿、观察突破；量价配合、趋势确认；破位止损、绝不恋战。"

PHASES: Tuple[str, ...] = (
    "①底部震荡", "②年线走平", "③均线粘合翘头", "④突破回踩确认", "⑤主升浪多头排列",
)

IRON_RULES: Tuple[Tuple[str, str], ...] = (
    ("250 日均线走平或缓慢向上，长期趋势停止下行。", "hard"),
    ("股价经历较长时间底部震荡，低点逐渐抬高。", "soft"),
    ("短期均线多头粘合（MA5/10/20/25/30/60 靠拢）。", "hard"),
    ("短期均线向上拐头，形成多头排列雏形。", "hard"),
    ("MA5 上穿 MA250（均线上穿，股价上穿不算）。", "hard"),
    ("MA5 上穿 MA25（近期成本转强）。", "soft"),
    ("突破有成交量配合，收盘站在年线之上。", "soft"),
    ("股价未过度远离均线，不追高。", "hard"),
    ("过去几年没有已完成数倍涨幅。", "soft"),
    ("买入前已设定止损位与仓位，收盘有效跌破即退出。", "hard"),
)

# ---------------------------------------------------------------------------
# 可调参数（集中管理；Web 参数页与回测都从这里取默认）
# ---------------------------------------------------------------------------

DEFAULTS: Dict[str, float] = {
    # 数据 / 回看
    "LOOKBACK": 750,          # 策略回看日 K 根数（≥250 线 + 约 3 年历史）
    "MIN_BARS": 300,          # 少于此根数判数据不足
    # 平
    "FLAT_WIN": 60,           # MA250 走平比较窗口（交易日）
    "FLAT_TOL": 0.010,        # MA250 窗口内变动 ≤1% = 走平
    "FLAT_DOWN_MAX": -0.005,  # MA250 窗口变动下限，低于此=仍明显下行（否决）
    "BASE_QTL_MAX": 0.35,     # 现价在回看窗口的价格分位上限（底部区）
    "BASE_QTL_WIN": 500,      # 价格分位回看根数
    # 粘
    "CLUSTER_MAS": "5,10,20,25,30,60",  # 参与粘合判定的均线组（逗号分隔）
    "CLUSTER_MAX": 0.050,     # 组内 (max-min)/min ≤5% = 粘合
    "CLUSTER_DAYS": 5,        # 粘合持续交易日数
    "CLUSTER_LOOKBACK": 30,   # 突破前回溯窗口：该窗口内曾连续粘合即可（时序正确）
    # 翘
    "UP_WIN": 5,              # MA5 拐头比较窗口
    "UP_MIN_RISE": 0.0,       # MA5[t] > MA5[t-UP_WIN] 的最小涨幅（>0 即拐头）
    # 穿
    "CROSS_MA": 250,          # 主上穿均线（硬条件，默认年线）
    "CROSS_MA_AUX": 25,       # 辅助上穿均线（软条件）
    "CROSS_CLOSE_ABOVE": 1,   # 是否要求收盘站上 MA250（1/0）
    "VOL_EXPAND": 1.5,        # 突破量 / MA20(量) ≥1.5 = 放量
    "VOL_MA_N": 20,           # 成交量均线窗口
    # 踩
    "PULLBACK_DAYS": 10,      # 突破后回踩观察窗口
    "PULLBACK_TOUCH": 1.02,   # 回踩触及 MA250×1.02 视为触及年线
    "PULLBACK_HOLD": 0.98,    # 回踩后收盘收回 ≥ MA250×0.98 视为守住
    # 涨
    "RESURGE_VOL": 1.2,       # 回踩后放量：vol / MA5(量) ≥1.2
    # 不追高 / 筛选
    "CHASE_MA250_MAX": 0.15,  # close/MA250 - 1 ≤15%
    "CHASE_MA5_MAX": 0.08,    # close/MA5 - 1 ≤8%
    "MAX_GAIN_3Y": 3.0,       # close[t]/close[t-750] ≤3（未数倍炒作）
    "MAX_PRICE": 10.0,        # 股价偏好上限（软，0=不限）
    "MAX_CAP": 5000000000.0,  # 市值偏好上限 50 亿（软，0=不限）
    "MIN_AMOUNT": 50000000.0, # 20 日均额下限 5000 万（流动性，0=不限）
    # 有效跌破止损（用户确认口径）
    "STOP_BREAK": 0.03,       # 收盘相对 MA250 破线幅度 ≥3% = 有效跌破
    "STOP_CONSEC_DAYS": 3,    # 连续 3 日收盘低于 MA250 = 有效跌破
    "STOP_BUFFER": 0.0,       # 止损展示缓冲（默认 0，直接用 MA250）
    "LOT_SIZE": 100,          # A 股一手
}

# Web 参数页元数据：(分组, [(key, 中文名, 类型, 下限, 上限, 步长, 说明), ...])
# 类型: int / float / str。单一来源：页面渲染、校验、默认值都读这里。
PARAM_FIELDS: Tuple[Tuple[str, Tuple[Tuple[str, str, str, Any, Any, Any, str], ...]], ...] = (
    ("数据与窗口", (
        ("LOOKBACK", "回看根数", "int", 300, 2000, 50, "策略读取的历史日K根数"),
        ("MIN_BARS", "最少根数", "int", 100, 750, 10, "低于此判数据不足"),
    )),
    ("平·年线走平", (
        ("FLAT_WIN", "走平窗口(日)", "int", 10, 250, 5, "MA250 比较窗口"),
        ("FLAT_TOL", "走平容差", "float", 0.001, 0.05, 0.001, "窗口内变动绝对值上限"),
        ("FLAT_DOWN_MAX", "下行下限", "float", -0.05, 0.0, 0.001, "低于此仍明显下行，否决"),
        ("BASE_QTL_MAX", "底部价格分位上限", "float", 0.1, 1.0, 0.05, "现价在历史区间的分位上限"),
        ("BASE_QTL_WIN", "分位回看根数", "int", 100, 1000, 50, "价格分位回看"),
    )),
    ("粘·均线粘合", (
        ("CLUSTER_MAS", "粘合均线组", "str", None, None, None, "逗号分隔，如 5,10,20,25,30,60"),
        ("CLUSTER_MAX", "离散度上限", "float", 0.01, 0.20, 0.005, "(max-min)/min 上限"),
        ("CLUSTER_DAYS", "持续天数", "int", 1, 30, 1, "粘合需持续的交易日数"),
        ("CLUSTER_LOOKBACK", "突破前回溯窗口", "int", 5, 120, 5, "穿信号前多少日内曾粘合即可"),
    )),
    ("翘·短线拐头", (
        ("UP_WIN", "拐头窗口(日)", "int", 2, 20, 1, "MA5 比较窗口"),
        ("UP_MIN_RISE", "最小拐头涨幅", "float", 0.0, 0.1, 0.005, "超过 0 即向上拐头"),
    )),
    ("穿·均线上穿", (
        ("CROSS_MA", "主上穿均线", "int", 5, 250, 5, "硬条件，默认 250"),
        ("CROSS_MA_AUX", "辅助上穿均线", "int", 5, 120, 5, "软条件，默认 25"),
        ("CROSS_CLOSE_ABOVE", "要求收盘站上年线", "int", 0, 1, 1, "1=要求 close>MA250"),
        ("VOL_EXPAND", "突破放量倍数", "float", 1.0, 5.0, 0.1, "突破量/均量下限"),
        ("VOL_MA_N", "量均线窗口", "int", 5, 60, 5, "成交量均线"),
    )),
    ("踩·回踩确认", (
        ("PULLBACK_DAYS", "回踩观察天数", "int", 3, 30, 1, "突破后观察窗口"),
        ("PULLBACK_TOUCH", "触及系数", "float", 1.0, 1.10, 0.01, "最低价≤MA250×系数"),
        ("PULLBACK_HOLD", "收回系数", "float", 0.90, 1.0, 0.01, "收盘≥MA250×系数"),
    )),
    ("涨·回踩再放量", (
        ("RESURGE_VOL", "再放量倍数", "float", 1.0, 3.0, 0.1, "回踩后量/MA5量下限"),
    )),
    ("筛选与不追高", (
        ("CHASE_MA250_MAX", "距年线上限", "float", 0.0, 1.0, 0.05, "close/MA250-1 上限"),
        ("CHASE_MA5_MAX", "距MA5上限", "float", 0.0, 0.5, 0.01, "close/MA5-1 上限"),
        ("MAX_GAIN_3Y", "历史涨幅上限", "float", 1.0, 20.0, 0.5, "close/close[-750] 上限"),
        ("MAX_PRICE", "股价上限(0不限)", "float", 0.0, 200.0, 5.0, "软偏好"),
        ("MAX_CAP", "市值上限元(0不限)", "float", 0.0, 5e11, 1e9, "软偏好，需注入市值"),
        ("MIN_AMOUNT", "20日均额下限(0不限)", "float", 0.0, 1e9, 1e7, "流动性"),
    )),
    ("止损·有效跌破", (
        ("STOP_BREAK", "破线幅度", "float", 0.0, 0.10, 0.005, "收盘相对MA250跌幅≥此值退出"),
        ("STOP_CONSEC_DAYS", "连续跌破天数", "int", 1, 10, 1, "连续N日收盘低于MA250退出"),
        ("STOP_BUFFER", "止损缓冲", "float", 0.0, 0.05, 0.005, "止损价展示缓冲"),
    )),
    ("交易", (
        ("LOT_SIZE", "一手股数", "int", 100, 1000, 100, "A 股一手 100 股"),
    )),
)


# ---------------------------------------------------------------------------
# 基础工具（纯 Python，不依赖 pandas / numpy）
# ---------------------------------------------------------------------------

def _f(v: Any) -> Optional[float]:
    """安全转 float：None / 布尔 / 非数值 / NaN / Inf 一律 None。"""
    if v is None or isinstance(v, bool):
        return None
    try:
        x = float(v)
    except (TypeError, ValueError):
        return None
    return None if (math.isnan(x) or math.isinf(x)) else x


def _normalize_bars(bars: Any) -> List[Dict[str, Any]]:
    """归一 K 线为按时间升序的 dict 列表（兼容 dict / 对象 / BarSeries.bars）。"""
    if bars is None:
        return []
    if isinstance(bars, dict) and "bars" in bars:
        bars = bars.get("bars")
    if not isinstance(bars, (list, tuple)):
        return []
    out: List[Dict[str, Any]] = []
    for b in bars:
        if isinstance(b, dict):
            def g(*k):
                return next((b[x] for x in k if x in b), None)
        else:
            def g(*k):
                return next((getattr(b, x) for x in k if hasattr(b, x)), None)
        dt = g("dt", "date", "日期")
        o, h, l, c = _f(g("open", "开盘价")), _f(g("high", "最高价")), \
            _f(g("low", "最低价")), _f(g("close", "收盘价"))
        vol = _f(g("volume", "成交量")) or 0.0
        amt = _f(g("amount", "成交额"))
        if None in (o, h, l, c) or min(o, h, l, c) <= 0 or h < l:
            continue
        out.append({"dt": str(dt)[:10] if dt is not None else "",
                    "open": o, "high": h, "low": l, "close": c,
                    "volume": max(0.0, vol), "amount": amt})
    return out


def _ma_series(closes: Sequence[float], n: int) -> List[Optional[float]]:
    """完整 n 日均线序列（前缀和 O(N)），样本不足处为 None。"""
    n = int(n)
    out: List[Optional[float]] = [None] * len(closes)
    if n <= 0 or len(closes) < n:
        return out
    run = 0.0
    for i, c in enumerate(closes):
        run += c
        if i >= n:
            run -= closes[i - n]
        if i >= n - 1:
            out[i] = run / n
    return out


def _vol_ma(vols: Sequence[float], n: int) -> List[Optional[float]]:
    return _ma_series(vols, n)


def _parse_mas(s: Any) -> List[int]:
    if isinstance(s, (list, tuple)):
        return sorted({int(x) for x in s if int(x) > 0})
    out = set()
    for x in str(s or "").split(","):
        x = x.strip()
        if x.isdigit() and int(x) > 0:
            out.add(int(x))
    return sorted(out)


def _qtl(lo: float, hi: float, c: float) -> Optional[float]:
    return (c - lo) / (hi - lo) if hi > lo else None


def _p(v: Optional[Dict], key: str, default: Any) -> Any:
    """从稀疏 params 取值，缺省用 DEFAULTS。"""
    if v and key in v and v[key] is not None:
        return v[key]
    return DEFAULTS[key]


# ---------------------------------------------------------------------------
# 六要素判定（全部接受预计算 ma dict + idx，供回测事件驱动复用）
# ---------------------------------------------------------------------------

def assess_flat(rows: List[Dict], ma: Dict[int, List[Optional[float]]],
                idx: int, p: Optional[Dict] = None) -> Dict[str, Any]:
    """平：MA250 走平 + 底部区域。"""
    win = int(_p(p, "FLAT_WIN", 60))
    tol = float(_p(p, "FLAT_TOL", 0.010))
    down = float(_p(p, "FLAT_DOWN_MAX", -0.005))
    qtl_max = float(_p(p, "BASE_QTL_MAX", 0.35))
    qwin = int(_p(p, "BASE_QTL_WIN", 500))
    m250 = ma.get(250) or []
    if idx >= len(m250) or m250[idx] is None or idx - win < 0 or m250[idx - win] is None:
        return {"ok": False, "flat": False, "base": False, "ma250": None,
                "chg": None, "qtl": None, "reason": "MA250 历史不足，无法判定走平"}
    cur, prev = m250[idx], m250[idx - win]
    chg = cur / prev - 1.0 if prev else None
    flat = chg is not None and abs(chg) <= tol and chg >= down
    # 时序关键：底部结构看「突破前」窗口，穿日价格已抬升，当日分位偏高属正常。
    # 取突破前 qwin 根的区间，用突破前收盘价算分位。
    pre = max(0, idx - int(_p(p, "CLUSTER_LOOKBACK", 30)))
    seg = rows[max(0, pre - qwin + 1): pre + 1]
    pre_close = rows[pre]["close"]
    hi = max(r["high"] for r in seg)
    lo = min(r["low"] for r in seg)
    qtl = _qtl(lo, hi, pre_close)
    base_ok = qtl is not None and qtl <= qtl_max
    ok = bool(flat and base_ok)
    return {
        "ok": ok, "flat": bool(flat), "base": bool(base_ok),
        "ma250": round(cur, 4), "chg": round(chg * 100, 3) if chg is not None else None,
        "qtl": round(qtl, 4) if qtl is not None else None,
        "reason": ("年线走平且突破前处底部区" if ok else
                   (f"年线{chg * 100:+.2f}%未走平" if chg is not None and not flat else
                    (f"突破前价格分位{qtl:.2f}偏高" if qtl is not None else "数据不足"))),
    }


def assess_cluster(rows: List[Dict], ma: Dict[int, List[Optional[float]]],
                   idx: int, p: Optional[Dict] = None) -> Dict[str, Any]:
    """粘：短中期均线粘合。

    时序关键：粘合是「突破前」的状态——穿日 MA5 已上翘发散，当天看离散度
    必然偏大。因此在 [idx-lookback, idx] 回溯窗口内寻找「曾连续 CLUSTER_DAYS
    日粘合」的区间，命中即视为满足（战法路径：先平+粘 → 再穿）。
    """
    mas = _parse_mas(_p(p, "CLUSTER_MAS", "5,10,20,25,30,60"))
    cmax = float(_p(p, "CLUSTER_MAX", 0.050))
    days = int(_p(p, "CLUSTER_DAYS", 5))
    lb = int(_p(p, "CLUSTER_LOOKBACK", 30))

    def spread_at(j: int) -> Optional[float]:
        if j < 0:
            return None
        vals = [ma[n][j] for n in mas
                if n in ma and j < len(ma[n]) and ma[n][j] is not None]
        if len(vals) < max(2, len(mas) - 1):
            return None
        return (max(vals) - min(vals)) / abs(min(vals)) if min(vals) else None

    ok, hit_idx, hit_spread = False, None, None
    lo = max(days - 1, idx - lb)
    for end in range(idx, lo - 1, -1):
        seq = [spread_at(j) for j in range(end - days + 1, end + 1)]
        if seq and all(x is not None and x <= cmax for x in seq):
            ok, hit_idx, hit_spread = True, end, spread_at(end)
            break
    cur = spread_at(idx)
    return {
        "ok": ok, "mas": mas, "spread": round(cur, 4) if cur is not None else None,
        "hit_spread": round(hit_spread, 4) if hit_spread is not None else None,
        "hit_date": rows[hit_idx]["dt"] if hit_idx is not None else None,
        "days": days, "lookback": lb,
        "reason": (f"突破前曾粘合{hit_spread * 100:.2f}%持续{days}日" if ok
                   else (f"回溯{lb}日内无连续{days}日粘合")),
    }


def assess_turn(ma: Dict[int, List[Optional[float]]], idx: int,
                p: Optional[Dict] = None) -> Dict[str, Any]:
    """翘：MA5 向上拐头且 MA5>MA10。"""
    win = int(_p(p, "UP_WIN", 5))
    rise = float(_p(p, "UP_MIN_RISE", 0.0))
    m5 = ma.get(5) or []
    m10 = ma.get(10) or []
    if idx >= len(m5) or m5[idx] is None or idx - win < 0 or m5[idx - win] is None:
        return {"ok": False, "ma5": None, "rise": None, "reason": "MA5 历史不足"}
    cur, prev = m5[idx], m5[idx - win]
    r = cur / prev - 1.0 if prev else None
    above10 = bool(idx < len(m10) and m10[idx] is not None and cur > m10[idx])
    ok = bool(r is not None and r > rise and above10)
    return {
        "ok": ok, "ma5": round(cur, 4),
        "rise": round(r * 100, 3) if r is not None else None,
        "above_ma10": above10,
        "reason": "短期均线向上拐头" if ok else (f"MA5 {win}日{r * 100:+.2f}%或未站上MA10"
                                            if r is not None else "数据不足"),
    }


def detect_cross(ma: Dict[int, List[Optional[float]]], idx: int,
                 p: Optional[Dict] = None) -> Dict[str, Any]:
    """穿：MA5 在 idx 当天上穿 MA250（均线上穿，非股价上穿）。"""
    cm = int(_p(p, "CROSS_MA", 250))
    aux = int(_p(p, "CROSS_MA_AUX", 25))
    m5, mlong = ma.get(5) or [], ma.get(cm) or []
    if idx < 1 or idx >= len(m5) or idx >= len(mlong) or \
            m5[idx] is None or m5[idx - 1] is None or \
            mlong[idx] is None or mlong[idx - 1] is None:
        return {"ok": False, "cross": False, "cross_aux": False,
                "reason": "均线数据不足，无法判定上穿"}
    cross = bool(m5[idx - 1] <= mlong[idx - 1] and m5[idx] > mlong[idx])
    maux = ma.get(aux) or []
    cross_aux = False
    if idx < len(maux) and maux[idx] is not None and maux[idx - 1] is not None:
        cross_aux = bool(m5[idx - 1] <= maux[idx - 1] and m5[idx] > maux[idx])
    return {
        "ok": cross, "cross": cross, "cross_aux": cross_aux, "ma": cm,
        "ma5": round(m5[idx], 4), "ma_long": round(mlong[idx], 4),
        "reason": (f"MA5 上穿 MA{cm}" if cross else "尚未发生均线级上穿"),
    }


def assess_pullback(rows: List[Dict], ma: Dict[int, List[Optional[float]]],
                    cross_idx: int, end_idx: int,
                    p: Optional[Dict] = None) -> Dict[str, Any]:
    """踩：突破后回踩年线获支撑。"""
    days = int(_p(p, "PULLBACK_DAYS", 10))
    touch = float(_p(p, "PULLBACK_TOUCH", 1.02))
    hold = float(_p(p, "PULLBACK_HOLD", 0.98))
    m250 = ma.get(250) or []
    seg = range(cross_idx + 1, min(end_idx, cross_idx + days) + 1)
    touched = held = False
    touch_idx = None
    for j in seg:
        if j >= len(m250) or m250[j] is None:
            continue
        if rows[j]["low"] <= m250[j] * touch:
            touched = True
            touch_idx = j
            if rows[j]["close"] >= m250[j] * hold:
                held = True
    ok = bool(touched and held)
    return {
        "ok": ok, "touched": touched, "held": held, "touch_idx": touch_idx,
        "reason": ("回踩年线获支撑，突破确认" if ok else
                   (f"已回踩{'但未收回' if touched else '，观察中'}")),
    }


def assess_resurge(rows: List[Dict], ma: Dict[int, List[Optional[float]]],
                   idx: int, p: Optional[Dict] = None) -> Dict[str, Any]:
    """涨：回踩后再度放量上涨。"""
    mult = float(_p(p, "RESURGE_VOL", 1.2))
    vma = ma.get("_vol5") or []
    if idx < 1 or idx >= len(rows) or idx >= len(vma) or vma[idx] is None:
        return {"ok": False, "reason": "量能数据不足"}
    vol = rows[idx]["volume"]
    vbase = vma[idx - 1] if idx - 1 < len(vma) else None
    ratio = vol / vbase if vbase and vbase > 0 else None
    up = rows[idx]["close"] > rows[idx - 1]["close"]
    ok = bool(ratio is not None and ratio >= mult and up)
    return {
        "ok": ok, "vol_ratio": round(ratio, 3) if ratio is not None else None,
        "up": bool(up),
        "reason": "回踩后放量上涨" if ok else "尚未出现再放量上涨",
    }


# ---------------------------------------------------------------------------
# 筛选 / 不追高 / 止损
# ---------------------------------------------------------------------------

def check_filters(rows: List[Dict], ma: Dict[int, List[Optional[float]]],
                  idx: int, p: Optional[Dict] = None,
                  context: Optional[Dict] = None) -> Dict[str, Any]:
    """筛选层：不追高、历史涨幅、股价/市值/流动性偏好。缺数据软降级不否决。"""
    ctx = context or {}
    m5 = (ma.get(5) or [None] * (idx + 1))[idx] if idx < len(ma.get(5) or []) else None
    m250 = (ma.get(250) or [None] * (idx + 1))[idx] if idx < len(ma.get(250) or []) else None
    c = rows[idx]["close"]
    chase250 = float(_p(p, "CHASE_MA250_MAX", 0.15))
    chase5 = float(_p(p, "CHASE_MA5_MAX", 0.08))
    maxgain = float(_p(p, "MAX_GAIN_3Y", 3.0))
    maxprice = float(_p(p, "MAX_PRICE", 10.0))
    maxcap = float(_p(p, "MAX_CAP", 5e9))
    minamt = float(_p(p, "MIN_AMOUNT", 5e7))

    d250 = c / m250 - 1.0 if m250 and m250 > 0 else None
    d5 = c / m5 - 1.0 if m5 and m5 > 0 else None
    chase_ok = bool((d250 is None or d250 <= chase250) and (d5 is None or d5 <= chase5))

    gain = None
    if idx >= 750 and rows[idx - 750]["close"] > 0:
        gain = c / rows[idx - 750]["close"]
    gain_ok = gain is None or gain <= maxgain

    amt_ma = ma.get("_amt20") or []
    amt = amt_ma[idx] if idx < len(amt_ma) else None
    liq_ok = (amt is None or minamt <= 0 or amt >= minamt)
    if amt is None and all("amount" in r and r["amount"] for r in rows[max(0, idx - 20):idx + 1]):
        vals = [r["amount"] for r in rows[max(0, idx - 20):idx + 1] if r.get("amount")]
        amt = sum(vals) / len(vals) if vals else None
        liq_ok = (amt is None or minamt <= 0 or amt >= minamt)

    price = _f(ctx.get("price")) if ctx.get("price") is not None else c
    cap = _f(ctx.get("mkt_cap"))
    price_ok = maxprice <= 0 or (price is not None and price <= maxprice)
    cap_ok = maxcap <= 0 or (cap is None or cap <= maxcap)  # 缺市值软降级

    hard_fail = []
    if not chase_ok:
        hard_fail.append("追高")
    if not gain_ok:
        hard_fail.append("历史涨幅过大")
    if not liq_ok:
        hard_fail.append("流动性不足")
    return {
        "chase_ok": chase_ok, "gain_ok": gain_ok, "liq_ok": liq_ok,
        "price_ok": bool(price_ok), "cap_ok": bool(cap_ok),
        "d250": round(d250 * 100, 2) if d250 is not None else None,
        "d5": round(d5 * 100, 2) if d5 is not None else None,
        "gain": round(gain, 2) if gain is not None else None,
        "price": price, "mkt_cap": cap,
        "amount20": round(amt, 0) if amt is not None else None,
        "ok": bool(chase_ok and gain_ok and liq_ok),
        "hard_fail": hard_fail,
        "reason": ("过滤通过" if chase_ok and gain_ok and liq_ok
                   else "、".join(hard_fail)),
    }


def check_stop(rows: List[Dict], ma: Dict[int, List[Optional[float]]],
               idx: int, p: Optional[Dict] = None) -> Dict[str, Any]:
    """有效跌破：收盘破年线 ≥3% 或 连续 N 日收盘低于年线（用户确认口径）。"""
    brk = float(_p(p, "STOP_BREAK", 0.03))
    consec_n = int(_p(p, "STOP_CONSEC_DAYS", 3))
    buf = float(_p(p, "STOP_BUFFER", 0.0))
    m250 = ma.get(250) or []
    if idx >= len(m250) or m250[idx] is None:
        return {"triggered": False, "reason": "数据不足", "stop_price": None}
    m = m250[idx]
    c = rows[idx]["close"]
    depth = (m - c) / m if m > 0 else 0.0  # 破线幅度（正=跌破）
    by_break = depth >= brk
    consec = 0
    for j in range(idx, -1, -1):
        if j < len(m250) and m250[j] is not None and rows[j]["close"] < m250[j]:
            consec += 1
        else:
            break
    by_consec = consec >= consec_n
    triggered = bool(by_break or by_consec)
    stop_price = round(m * (1 - brk - buf), 4)
    reason = ("有效跌破：收盘破年线%.2f%%≥%.1f%%" % (depth * 100, brk * 100) if by_break else
              ("有效跌破：连续%d日收盘低于年线" % consec if by_consec else
               "未有效跌破"))
    return {
        "triggered": triggered, "by_break": bool(by_break),
        "by_consec": bool(by_consec), "depth": round(depth * 100, 3),
        "consec_days": consec, "ma250": round(m, 4),
        "stop_price": stop_price, "reason": reason,
    }


# ---------------------------------------------------------------------------
# 编排：五阶段 / 三态结论 / 铁律检查
# ---------------------------------------------------------------------------

def _stage(flat: Dict, cluster: Dict, turn: Dict, cross: Dict,
           pullback: Dict, bull_align: bool) -> Tuple[int, str]:
    if not flat.get("ok"):
        return 1, PHASES[0]
    if not cluster.get("ok") or not turn.get("ok"):
        return 2, PHASES[1]
    if not cross.get("cross"):
        return 3, PHASES[2]
    if not (pullback.get("ok") or bull_align):
        return 4, PHASES[3]
    return 5, PHASES[4]


def evaluate(bars: Any, params: Optional[Dict] = None,
             context: Optional[Dict] = None) -> Dict[str, Any]:
    """单票评估：六要素 → 五阶段 → 铁律 → 三态结论（含止损/筛选）。

    ``params`` 稀疏覆盖任意 DEFAULTS 键；``context`` 注入 ``mkt_cap`` / ``price``。
    返回纯 dict（JSON 可序列化），``verdict`` ∈ {候选, 观察, 回避}，不产出评分。
    """
    rows = _normalize_bars(bars)
    p = params or {}
    out: Dict[str, Any] = {
        "verdict": "回避", "verdict_reason": "", "stage": 0, "stage_name": PHASES[0],
        "symbol": str((context or {}).get("symbol") or ""),
        "name": str((context or {}).get("name") or "未知"),
        "bars": len(rows), "disclaimer": DISCLAIMER, "motto": MOTTO,
    }
    if len(rows) < int(_p(p, "MIN_BARS", 300)):
        out["verdict_reason"] = f"日K仅{len(rows)}根，数据不足"
        return out
    lookback = min(int(_p(p, "LOOKBACK", 750)), len(rows))
    rows = rows[-lookback:]
    out["bars"] = len(rows)
    idx = len(rows) - 1
    closes = [r["close"] for r in rows]
    vols = [r["volume"] for r in rows]
    amts = [r.get("amount") or 0.0 for r in rows]

    mas = _parse_mas(_p(p, "CLUSTER_MAS", "5,10,20,25,30,60"))
    need = set(mas) | {5, 10, 20, 25, 30, 60, 250,
                       int(_p(p, "CROSS_MA", 250)), int(_p(p, "CROSS_MA_AUX", 25))}
    ma: Dict[int, List[Optional[float]]] = {n: _ma_series(closes, n) for n in need}
    ma["_vol5"] = _vol_ma(vols, 5)
    ma["_vol20"] = _vol_ma(vols, int(_p(p, "VOL_MA_N", 20)))
    ma["_amt20"] = _vol_ma(amts, 20)

    flat = assess_flat(rows, ma, idx, p)
    cluster = assess_cluster(rows, ma, idx, p)
    turn = assess_turn(ma, idx, p)
    cross = detect_cross(ma, idx, p)
    # 回踩：从最近一次上穿日起观察（若今日上穿，触及/确认留待后续）
    cross_idx = idx if cross["cross"] else _last_cross(ma, idx, p)
    pullback = assess_pullback(rows, ma, cross_idx, idx, p) if cross_idx is not None \
        else {"ok": False, "reason": "尚未上穿"}
    resurge = assess_resurge(rows, ma, idx, p)
    filt = check_filters(rows, ma, idx, p, context)
    stop = check_stop(rows, ma, idx, p)

    m5, m10, m20, m60, m250 = (ma[n][idx] if n in ma and idx < len(ma[n]) else None
                              for n in (5, 10, 20, 60, 250))
    bull_align = bool(m5 and m10 and m20 and m60 and m250 and
                      m5 > m10 > m20 > m60 > m250)

    stage_no, stage_name = _stage(flat, cluster, turn, cross, pullback, bull_align)
    out["stage"], out["stage_name"] = stage_no, stage_name

    checks = {
        "平": flat, "粘": cluster, "翘": turn, "穿": cross, "踩": pullback,
        "涨": resurge, "筛选": filt, "止损": stop,
    }
    out["checks"] = {k: {kk: vv for kk, vv in v.items() if kk != "mas"}
                     for k, v in checks.items()}
    out["snap"] = {
        "close": round(closes[idx], 4), "ma5": round(m5, 4) if m5 else None,
        "ma10": round(m10, 4) if m10 else None, "ma20": round(m20, 4) if m20 else None,
        "ma60": round(m60, 4) if m60 else None, "ma250": round(m250, 4) if m250 else None,
        "vol": round(vols[idx], 0), "date": rows[idx]["dt"],
    }
    out["stop_price"] = stop.get("stop_price")
    out["stop_triggered"] = bool(stop.get("triggered"))
    out["bull_align"] = bull_align

    # 铁律逐条（供展示），hard 项失败即否决候选
    hard = [
        flat.get("flat", False), cluster.get("ok", False), turn.get("ok", False),
        cross.get("cross", False), filt.get("chase_ok", False),
        not stop.get("triggered", False),
    ]
    soft = [cross.get("cross_aux", False), pullback.get("ok", False),
            bull_align, filt.get("gain_ok", False)]
    hard_pass = sum(1 for x in hard if x)
    rules = []
    for i, (text, sev) in enumerate(IRON_RULES):
        if i < len(hard):
            passed, level = hard[i], "hard"
        elif i - len(hard) < len(soft):
            passed, level = soft[i - len(hard)], "soft"
        else:
            passed, level = filt.get("gain_ok", False) if sev == "soft" else True, sev
        rules.append({"no": i + 1, "text": text, "severity": level,
                      "passed": bool(passed)})
    out["rules"] = rules
    out["hard_pass"] = f"{hard_pass}/{len(hard)}"

    # 三态结论
    if stop["triggered"]:
        out["verdict"] = "回避"
        out["verdict_reason"] = "收盘有效跌破年线，止损退出、绝不恋战：" + stop["reason"]
    elif not filt["ok"]:
        out["verdict"] = "回避"
        out["verdict_reason"] = "筛选未过：" + filt["reason"]
    elif all(hard) and (pullback["ok"] or bull_align or cross["cross"]):
        out["verdict"] = "候选"
        out["verdict_reason"] = "年线走平+均线粘合翘头+MA5上穿MA250，量价与止损齐备"
    elif stage_no >= 3 or flat["ok"] or cluster["ok"]:
        out["verdict"] = "观察"
        out["verdict_reason"] = f"处{stage_name}阶段，等待突破/回踩确认"
    else:
        out["verdict"] = "回避"
        out["verdict_reason"] = flat["reason"] if not flat["ok"] else "底部结构未成立"
    return out


def _last_cross(ma: Dict[int, List[Optional[float]]], idx: int,
                p: Optional[Dict] = None, lookback: int = 30) -> Optional[int]:
    """回看最近一次 MA5 上穿主均线发生的索引（用于突破后状态评估）。"""
    cm = int(_p(p, "CROSS_MA", 250))
    m5, ml = ma.get(5) or [], ma.get(cm) or []
    lo = max(1, idx - lookback)
    for j in range(idx, lo - 1, -1):
        if j < len(m5) and j < len(ml) and m5[j] is not None and ml[j] is not None \
                and m5[j - 1] is not None and ml[j - 1] is not None:
            if m5[j - 1] <= ml[j - 1] and m5[j] > ml[j]:
                return j
    return None


def compact(a: Dict[str, Any]) -> Dict[str, Any]:
    """落库精简字段（约数百 B/票，避免撑大 payload_json）。"""
    checks = a.get("checks") or {}
    return {
        "verdict": a.get("verdict"), "verdict_reason": a.get("verdict_reason"),
        "stage": a.get("stage"), "stage_name": a.get("stage_name"),
        "close": (a.get("snap") or {}).get("close"),
        "ma250": (a.get("snap") or {}).get("ma250"),
        "date": (a.get("snap") or {}).get("date"),
        "平": checks.get("平", {}).get("ok"), "粘": checks.get("粘", {}).get("ok"),
        "翘": checks.get("翘", {}).get("ok"), "穿": checks.get("穿", {}).get("ok"),
        "穿辅助": checks.get("穿", {}).get("cross_aux"),
        "踩": checks.get("踩", {}).get("ok"), "涨": checks.get("涨", {}).get("ok"),
        "d250": checks.get("筛选", {}).get("d250"),
        "gain": checks.get("筛选", {}).get("gain"),
        "stop": a.get("stop_price"), "stop_triggered": a.get("stop_triggered"),
        "hard": a.get("hard_pass"), "bull_align": a.get("bull_align"),
        "disclaimer": DISCLAIMER,
    }


__all__ = [
    "DISCLAIMER", "MOTTO", "PHASES", "IRON_RULES", "DEFAULTS", "PARAM_FIELDS",
    "assess_flat", "assess_cluster", "assess_turn", "detect_cross",
    "assess_pullback", "assess_resurge", "check_filters", "check_stop",
    "evaluate", "compact", "_normalize_bars", "_ma_series",
]

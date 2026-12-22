"""mystery.core.macd — MACD(12,26,9) 计算与金叉/死叉判定（W103）。

纯函数，只依赖标准库；输入为按时间升序的收盘价序列，输出 DIF/DEA/MACD 柱
及金叉/死叉状态。供分钟级 MACD 监控（30min/60min）与个股分析结果复用。

口径：
- EMA12/EMA26：首个值用第一根 close 初始化（SMA 种子），之后
  EMA_t = close_t * 2/(N+1) + EMA_{t-1} * (N-1)/(N+1)
- DIF = EMA12 - EMA26；DEA = DIF 的 9 日 EMA；MACD 柱 = (DIF - DEA) * 2
- 金叉：前一根 DIF<=DEA 且当根 DIF>DEA（由下往上穿）
- 死叉：前一根 DIF>=DEA 且当根 DIF<DEA（由上往下穿）
- 状态：最近一根 DIF>DEA 记 "金叉"（多头），否则 "死叉"（空头）

预热：MACD(12,26,9) 稳定约需 80 根（EMA26 收敛 60 + DEA 收敛 21），
20 天 30min=160 根、60min=80 根，恰好满足（见 W102 估算文档）。
"""
from __future__ import annotations

import os
from datetime import datetime
from typing import Dict, List, Optional, Sequence


def ema(values: Sequence[float], period: int) -> List[float]:
    """标准 EMA，首值用序列第一个值初始化。"""
    if not values:
        return []
    alpha = 2.0 / (period + 1)
    out = [float(values[0])]
    prev = out[0]
    for v in values[1:]:
        prev = float(v) * alpha + prev * (1 - alpha)
        out.append(prev)
    return out


def _in_deadzone(dif: float, dea: float, abs_min: float,
                 rel_ratio: float) -> bool:
    """W184：DIF/DEA 是否落在粘合死区内（差值小于阈值）。

    阈值 = max(abs_min, rel_ratio * max(|DIF|, |DEA|))——绝对值下限兜底
    （低价股 DIF 本身很小），相对比例适配高价股/大幅波动。默认两个参数
    均为 0，等价于关闭死区（向后兼容）。
    """
    if abs_min <= 0 and rel_ratio <= 0:
        return False
    thr = max(abs_min or 0.0,
              (rel_ratio or 0.0) * max(abs(dif), abs(dea)))
    return abs(dif - dea) < thr


def macd(closes: Sequence[float], fast: int = 12, slow: int = 26,
         signal: int = 9, deadzone_abs: float = 0.0,
         deadzone_rel: float = 0.0) -> Dict[str, object]:
    """计算 MACD 并返回最新状态 + 全序列（供判定交叉）。

    W184 粘合死区：deadzone_abs/deadzone_rel 默认 0（关闭），行为不变；
    分钟监控显式传入阈值，DIF/DEA 差值落在死区内时 state 记「粘合」、
    cross 置 None（不触发金叉/死叉翻转通知），消除临界抖动假信号。

    Returns:
        dict:
          dif_list/dea_list/hist_list: 全序列
          dif/dea/hist: 最新一根的值
          state: "金叉" | "死叉" | "粘合"（最新一根 DIF 与 DEA 相对位置）
          cross: "golden" | "death" | None（最新一根是否刚发生交叉）
          bars: 参与计算根数
    """
    closes = [float(x) for x in closes if x is not None]
    n = len(closes)
    if n < 2:
        return {"dif_list": [], "dea_list": [], "hist_list": [],
                "dif": None, "dea": None, "hist": None,
                "state": "未知", "raw_state": "未知", "cross": None, "bars": n}
    ema_fast = ema(closes, fast)
    ema_slow = ema(closes, slow)
    dif_list = [f - s for f, s in zip(ema_fast, ema_slow)]
    dea_list = ema(dif_list, signal)
    hist_list = [(d - e) * 2 for d, e in zip(dif_list, dea_list)]

    dif, dea, hist = dif_list[-1], dea_list[-1], hist_list[-1]
    in_zone = _in_deadzone(dif, dea, deadzone_abs, deadzone_rel)
    # raw_state：真实 DIF/DEA 方向，不受死区影响（W249 展示口径）。
    # 报告/状态表展示必须用真实方向——死区内 DIF<DEA 就是死叉，不能因
    # 通知抑制（state=粘合）而在报告里残留旧的金叉快照。
    raw_state = "金叉" if dif > dea else ("死叉" if dif < dea else "粘合")
    # state：最新一根相对位置（死区内记「粘合」，供通知翻转门闩用，保留 W184 语义）
    state = "粘合" if in_zone else raw_state
    # 交叉：需至少 2 根，比较前一根与当根；死区内不报交叉
    cross = None
    if n >= 2 and not in_zone:
        p_dif, p_dea = dif_list[-2], dea_list[-2]
        # 前一根也需在死区外，避免「粘合→翻正」被当作新金叉
        if not _in_deadzone(p_dif, p_dea, deadzone_abs, deadzone_rel):
            if p_dif <= p_dea and dif > dea:
                cross = "golden"
            elif p_dif >= p_dea and dif < dea:
                cross = "death"
    return {
        "dif_list": dif_list, "dea_list": dea_list, "hist_list": hist_list,
        "dif": round(dif, 4), "dea": round(dea, 4), "hist": round(hist, 4),
        "state": state, "raw_state": raw_state, "cross": cross, "bars": n,
    }


# ---- W573：均线交叉判断（MA fast/slow 替代 DIF/DEA 金叉死叉）----

def ma(values: Sequence[float], period: int) -> List[float]:
    """简单移动平均 SMA：不足 period 的位置用已有点均值（与 EMA 种子口径一致，避免前段空洞）。"""
    vals = [float(x) for x in values if x is not None]
    if not vals:
        return []
    out: List[float] = []
    win: List[float] = []
    for v in vals:
        win.append(v)
        if len(win) > period:
            win.pop(0)
        out.append(sum(win) / len(win))
    return out


def ma_cross(closes: Sequence[float], fast: int = 5, slow: int = 10,
             deadzone_abs: float = 0.0, deadzone_rel: float = 0.0) -> Dict[str, object]:
    """W573：以 MA(fast) / MA(slow) 交叉判断金叉/死叉，输出结构与 macd() 兼容。

    映射：dif=MA_fast, dea=MA_slow, hist=(MA_fast-MA_slow)。下游 summarize /
    状态表 / 通知无需改动即可复用（字段语义从 DIF/DEA 变为 MA快/MA慢）。

    口径（对齐 MACD 死区语义）：
    - raw_state：MA_fast>MA_slow 记「金叉」，否则「死叉」，相等「粘合」；
    - state：落在死区时「粘合」（抑制通知翻转），否则 raw_state；
    - cross：fast 上穿 slow=golden、下穿=death（前一根与当根均在死区外）；
    - 死区阈值 = max(deadzone_abs, deadzone_rel * |MA_slow|)（相对用慢线价基准）。
    """
    vals = [float(x) for x in closes if x is not None]
    n = len(vals)
    fast = max(1, int(fast))
    slow = max(2, int(slow))
    if fast >= slow:
        fast, slow = min(fast, slow - 1), max(slow, fast + 1)
    if n < 2:
        return {"dif_list": [], "dea_list": [], "hist_list": [],
                "dif": None, "dea": None, "hist": None,
                "state": "未知", "raw_state": "未知", "cross": None, "bars": n}
    fl = ma(vals, fast)
    sl = ma(vals, slow)
    hl = [f - s for f, s in zip(fl, sl)]

    def _zone(f: float, s: float) -> bool:
        if deadzone_abs <= 0 and deadzone_rel <= 0:
            return False
        thr = max(deadzone_abs or 0.0, (deadzone_rel or 0.0) * abs(s))
        return abs(f - s) < thr

    f, s = fl[-1], sl[-1]
    in_zone = _zone(f, s)
    raw_state = "金叉" if f > s else ("死叉" if f < s else "粘合")
    state = "粘合" if in_zone else raw_state
    cross = None
    if n >= 2 and not in_zone:
        pf, ps = fl[-2], sl[-2]
        if not _zone(pf, ps):
            if pf <= ps and f > s:
                cross = "golden"
            elif pf >= ps and f < s:
                cross = "death"
    return {
        "dif_list": fl, "dea_list": sl, "hist_list": hl,
        "dif": round(f, 4), "dea": round(s, 4), "hist": round(f - s, 4),
        "state": state, "raw_state": raw_state, "cross": cross, "bars": n,
    }


def summarize(result: Dict[str, object]) -> Dict[str, object]:
    """精简对外输出（去全序列），供快照表/通知/分析结果使用。

    W249：带出 raw_state（真实 DIF/DEA 方向，不受粘合死区影响）。状态表与
    报告展示存 raw_state；通知翻转门闩继续用 state（含粘合），两者分工。
    """
    return {
        "dif": result.get("dif"),
        "dea": result.get("dea"),
        "hist": result.get("hist"),
        "state": result.get("state"),
        "raw_state": result.get("raw_state", result.get("state")),
        "cross": result.get("cross"),
        "bars": result.get("bars"),
    }


# ---- W596：分钟监控公共常量与未收盘 bar 剔除（从已删除的 minute_macd.py 迁入）----
_MIN_BARS = 40  # MACD 最少根数（W150c）
_DEADZONE_ABS = float(os.environ.get("MYSTERY_MACD_DEADZONE_ABS", "0.01"))
_DEADZONE_REL = float(os.environ.get("MYSTERY_MACD_DEADZONE_REL", "0.02"))


def _drop_unclosed_bar(bars: List[Dict], now: Optional[datetime] = None) -> List[Dict]:
    """W184：剔除仍在形成中的最后一根 bar，避免盘中半成品触发假交叉。

    30m/60m bar 的 dt 是该 bar 对应时段的结束时刻；盘中若 now 早于该时刻，
    说明这根还没走完，从尾部连续剔除 dt 时刻 > now 的 bar。
    """
    if not bars:
        return bars
    now = now or datetime.now()
    out = list(bars)
    while out:
        dt_str = out[-1].get("dt") or ""
        try:
            bar_dt = datetime.strptime(dt_str[:16], "%Y-%m-%d %H:%M")
        except (ValueError, TypeError):
            break
        if bar_dt > now:
            out.pop()
        else:
            break
    return out

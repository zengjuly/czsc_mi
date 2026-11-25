"""mystery.services.watch_schedule — 观测条件按周期心跳调度（W164）。

背景：观测规则的条件可跨 daily/weekly/30m/60m 四种周期，而各周期 K 线
"完整"的时刻不同。若在 K 线尚未收完时检测，会用半成品 K 误报。本模块把
"何时该检测哪个周期"收敛为一个纯函数，供统一心跳入口 ``watch check
--schedule`` 在多个 cron 时刻调用；非触发时刻返回空列表（快速 no-op）。

触发时刻（北京时间，A股交易时段 09:30-11:30 / 13:00-15:00）：
  - 30m ：每根 30 分钟 K 收完 +1 分钟
          10:01 10:31 11:01 11:31 13:31 14:01 14:31 15:01
  - 60m ：每根 60 分钟 K 收完 +1 分钟
          10:31 11:31 14:01 15:01
  - daily：交易日收盘且日报同步完成后（默认 18:15，可用 daily_hm 覆盖）
  - weekly：仅每周五的 daily 时刻一并检测（周末 K 才算完整一周）

设计：纯函数、零 IO、零外部依赖，便于单测覆盖全部时点；cron 只需在
上述时刻调用统一入口，由本函数决定本次实际检测哪些周期。
"""
from __future__ import annotations

from datetime import datetime
from typing import Iterable, List, Optional, Tuple
from zoneinfo import ZoneInfo

# 30 分钟 K 收完 +1 分钟（hour, minute）
_SLOT_30M: Tuple[Tuple[int, int], ...] = (
    (10, 1), (10, 31), (11, 1), (11, 31),
    (13, 31), (14, 1), (14, 31), (15, 1),
)
# 60 分钟 K 收完 +1 分钟
_SLOT_60M: Tuple[Tuple[int, int], ...] = (
    (10, 31), (11, 31), (14, 1), (15, 1),
)
# 日线默认检测时刻（收盘 + 日报同步完成后：daily_pipeline 18:00 触发，
# 其 1/5 先同步当日日K，5.5/5 再跑 watch check --schedule，此刻日K已完整）
_DAILY_HM: Tuple[int, int] = (18, 0)
_WEEKDAY_FRIDAY = 4  # datetime.weekday(): Mon=0 ... Fri=4


def _beijing(now: Optional[datetime]) -> datetime:
    if now is None:
        return datetime.now(ZoneInfo("Asia/Shanghai"))
    if now.tzinfo is None:
        return now.replace(tzinfo=ZoneInfo("Asia/Shanghai"))
    return now.astimezone(ZoneInfo("Asia/Shanghai"))


def due_periods(now: Optional[datetime] = None, *,
                daily_hm: Optional[Iterable[int]] = None) -> List[str]:
    """返回此刻 K 线刚完整、应当检测的周期列表。

    Args:
        now: 待判断时刻；None 取当前北京时间。 naive datetime 按北京时间处理。
        daily_hm: 覆盖日线检测时刻，形如 (18, 15)；默认 18:15。

    Returns:
        周期列表（可能为空）。工作日之外只可能是空（周末无新 K）。
    """
    d = _beijing(now)
    hm = (d.hour, d.minute)
    out: List[str] = []
    if d.weekday() >= 5:  # 周六/周日：无新 K，跳过
        return out
    if hm in _SLOT_30M:
        out.append("30m")
    if hm in _SLOT_60M:
        out.append("60m")
    dh = tuple(daily_hm) if daily_hm else _DAILY_HM
    if hm == tuple(dh[:2]):
        out.append("daily")
        if d.weekday() == _WEEKDAY_FRIDAY:
            out.append("weekly")
    return out


def heartbeat_cron_hints() -> List[str]:
    """返回建议在 crontab 中配置的触发时刻（hour, minute），便于运维核对。"""
    seen = set()
    for h, m in (*_SLOT_30M, *_SLOT_60M, _DAILY_HM):
        seen.add((h, m))
    return [f"{m} {h}" for h, m in sorted(seen)]

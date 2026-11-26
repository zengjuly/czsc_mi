"""mystery.services.yearline_wave_scan — 250 日线主升浪扫描编排（只读、失败降级）。

职责：把 ``core.yearline_wave`` 的纯规则挂到扫描结果（写 ``payload_json``
的 ``yearline_wave`` 键），供 Web / Excel / 信号过滤消费。与 wave3 完全平行：

- 不评分、不联网（离线只读本地库日 K）、不写业务库；
- 参数经 ``runtime_settings.yearline_options_normalized()`` 统一读取
  （覆盖层 + env，Web 参数页可热改，CLI / 扫描 / 回测同口径）；
- 单票异常硬隔离：任何失败都不影响既有扫描结果。
"""
from __future__ import annotations

import logging
from typing import Any, Dict, List, Optional

from ..core import yearline_wave as yw
from . import runtime_settings as rts
from .wave3_scan import _daily_from_db, _records

logger = logging.getLogger(__name__)


def params_from_settings() -> Dict[str, Any]:
    """从运行时覆盖层读参数（稀疏 dict），交给 core 覆盖 DEFAULTS。"""
    try:
        return rts.yearline_options_params()
    except Exception as exc:  # noqa: BLE001
        logger.warning("[yearline] 读取运行时参数失败，用代码默认: %s", str(exc)[:100])
        return {}


def evaluate_one(db: Any, symbol: str, name: str = "",
                 params: Optional[Dict] = None,
                 context: Optional[Dict] = None) -> Dict[str, Any]:
    """单票评估：本地日 K → core.evaluate → 精简字段。失败返回回避，不抛。"""
    try:
        series = _daily_from_db(db, symbol)
        rows = _records(series)
        ctx = {"symbol": symbol, "name": name, **(context or {})}
        a = yw.evaluate(rows, params=params, context=ctx)
        return yw.compact(a)
    except Exception as exc:  # noqa: BLE001
        return {"verdict": "回避", "verdict_reason": str(exc)[:80],
                "data_ok": False, "disclaimer": yw.DISCLAIMER}


def attach_yearline_to_results(results: List[Dict[str, Any]], *, db: Any,
                                progress_cb: Any = None) -> Dict[str, Any]:
    """给 ``scan_market`` 的 results 原地附加年线战法字段（旧路径 / 小池用）。

    与 ``attach_wave3_to_results`` 同用法：写库前调用，字段随 payload_json 落库。
    大池走 streaming_scan 的流式逐票路径（见 ``_yearline_one``），本函数供
    CLI / 自选股 / 非流式回退路径使用。
    """
    off = {"enabled": False, "scanned": 0, "candidates": 0}
    if not results:
        return off
    try:
        eff = rts.yearline_options_effective()
        if str(eff.get("MYSTERY_YEARLINE_ENABLED", "1")).strip() in ("0", "false", "no", "off"):
            return off
    except Exception:
        pass
    params = params_from_settings()
    n = cand = 0
    total = len(results)
    for i, d in enumerate(results):
        try:
            sym = str(d.get("symbol") or "")
            c = evaluate_one(db, sym, str(d.get("name") or ""), params=params)
            d["yearline_wave"] = c
            n += 1
            if c.get("verdict") == "候选":
                cand += 1
        except Exception as exc:  # noqa: BLE001
            d["yearline_wave"] = {"verdict": "回避", "verdict_reason": str(exc)[:60]}
        if progress_cb:
            try:
                progress_cb(i + 1, total)
            except Exception:
                pass
    return {"enabled": True, "scanned": n, "candidates": cand,
            "disclaimer": yw.DISCLAIMER}

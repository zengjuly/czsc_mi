"""mystery.services.financial_prefetch — W190 治本：扫描前批量预取财务入库。

背景
----
W186 把扫描链 ``fill_financial`` 放开为 True，对缺财务的股票逐只外呼 fuyao：
``get_financial``（valuations-snapshot 1 次）+ ``get_indicators``（最近 3 个
财报季度逐个尝试，最多 3 次）。全市场 5584 只中约一半缺财务时，逐只外呼使
扫描从 35 分钟恶化到近 2 小时——进程 90% 时间在等网络 IO（实测 CPU 时间仅
4 分钟 / 墙钟 46 分钟）。

治本思路
--------
把「在线补齐」从扫描过程（逐票）前移到扫描开始前的**批量预取**：

* 复用 valuation-sync 的 ``valuations-snapshot`` 批量接口（100 只/批，
  250 只约 3.4 秒），一次性把 PE/PB 写库；
* 扫描链随后只读库内财务（ctx_cache），不再逐票外呼；
* roe 来自 ``financials-indicators``（fuyao 只支持单个 --thscode，无法批量），
  本模块不补——库内已有 roe 由 COALESCE 保留，缺失则规则按 unknown 降级。

盘中可用：估值快照盘中在变但仅用于展示 PE/PB，扫描求快，故不强制收盘后；
失败逐批记录、不致命，缺财务的票仍按库内已有值/缺数降级，不影响扫描主体。

按 AGENTS.md §0，本模块只编排 IO（fuyao 批量命令 + SQLite 写库），不含
业务评分逻辑；纯函数部分（统计/合并）可单测。
"""
from __future__ import annotations

import logging
import os
import time
from typing import Any, Dict, List, Optional

logger = logging.getLogger(__name__)

# 与 valuation_sync 一致的批量大小；单批超时（秒）。
PREFETCH_BATCH = 100
PREFETCH_TIMEOUT = int(os.environ.get("MYSTERY_FIN_PREFETCH_TIMEOUT", "90"))
# 是否启用扫描前预取（默认开；显式 0 关闭回退旧行为）。
PREFETCH_ENV = "MYSTERY_SCAN_PREFETCH_FIN"


def prefetch_enabled() -> bool:
    """扫描前财务预取是否启用（env 显式 0/false/no 关闭）。"""
    return os.environ.get(PREFETCH_ENV, "1").strip().lower() not in (
        "0", "false", "no", "off")


def prefetch_financials(svc, codes: List[str], *,
                        batch: int = PREFETCH_BATCH,
                        timeout: int = PREFETCH_TIMEOUT,
                        progress_cb=None) -> Dict[str, Any]:
    """扫描前批量拉 PE/PB 并写库（幂等，COALESCE 保留已有字段）。

    :param svc: AnalysisService 实例（用其 market.ths / market.db）
    :param codes: 本次扫描的全部代码（db_code 或裸码，内部归一）
    :param batch: 每批只数（默认 100）
    :param timeout: 单批 fuyao 超时（秒）
    :param progress_cb: 可选回调 (done, total)，用于写台账进度
    :return: {ok, requested, valuation_n, updated, failed, elapsed, note}
    """
    t0 = time.time()
    codes = [c for c in (codes or []) if c]
    out: Dict[str, Any] = {
        "ok": False, "requested": len(codes), "valuation_n": 0,
        "updated": 0, "failed": 0, "elapsed": 0.0, "note": "",
    }
    if not codes:
        out["note"] = "待预取列表为空"
        return out

    from .valuation_sync import _batch_fetch, _items, _latest_report_date

    ths = svc.market.ths
    db = svc.market.db
    ths_codes = [ths._to_ths_code(c) for c in codes]

    # 阶段1：批量估值快照（PE/PB），100 只/批。
    vals = _batch_fetch(svc, "valuations-snapshot", ths_codes, timeout=timeout)

    try:
        fallback_rd = (ths._latest_report_quarters(1) or [""])[0]
    except Exception:  # noqa: BLE001
        fallback_rd = ""

    done = 0
    for code, tc in zip(codes, ths_codes):
        done += 1
        rec = vals.get(tc)
        if not rec:
            out["failed"] += 1
        else:
            pe = _num(rec.get("pe_ttm"))
            pb = _num(rec.get("pb_mrq"))
            if pe is not None or pb is not None:
                out["valuation_n"] += 1
                try:
                    rd = _latest_report_date(svc, code, fallback_rd) or fallback_rd
                    if rd:
                        # COALESCE 写库：只覆盖 PE/PB，roe/股息等库内已有值保留。
                        db.set_financial(code, rd, pe=pe, pb=pb)
                        out["updated"] += 1
                    else:
                        out["failed"] += 1
                except Exception as e:  # noqa: BLE001
                    out["failed"] += 1
                    logger.debug(f"[fin_prefetch] {code} 写库失败: {str(e)[:60]}")
            else:
                out["failed"] += 1
        if progress_cb and done % 200 == 0:
            try:
                progress_cb(done, len(codes))
            except Exception:  # noqa: BLE001
                pass

    out["elapsed"] = round(time.time() - t0, 2)
    out["ok"] = out["updated"] > 0
    out["note"] = (f"批量预取 PE/PB：{out['updated']}/{len(codes)} 只写库，"
                   f"耗时 {out['elapsed']}s（roe 不批量补，用库内已有值）")
    logger.info("[fin_prefetch] %s", out["note"])
    return out


def _num(v) -> Optional[float]:
    """安全转 float；空串/None/非法值返回 None。"""
    if v in (None, ""):
        return None
    try:
        return float(v)
    except (TypeError, ValueError):
        return None


__all__ = ["prefetch_enabled", "prefetch_financials", "PREFETCH_ENV"]

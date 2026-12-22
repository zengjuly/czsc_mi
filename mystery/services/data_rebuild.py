"""mystery.services.data_rebuild — W190：各类数据全量重建的统一入口。

为 Web「数据维护」页提供可复用的重建能力。每个 target 映射到既有服务函数，
不重复实现业务逻辑；全部返回结构化 dict（ok/note/counts/elapsed），异常
硬隔离，绝不因单项失败影响别的 target。

Targets
-------
* indexes   : 8 只宽基指数日K（sync_major_indexes force）
* stocks    : 证券列表缓存（ths tickers-list --refresh-cache）
* sectors   : 板块指数日K + 成分股（sync_sector_kline / sync_sector_constituents）
* daily     : 个股日K全量（sync_market periods=['daily'] force）
* weekly    : 个股周K全量（sync_market periods=['weekly'] force）
* monthly   : 个股月K全量（sync_market periods=['monthly'] force）
* min30     : 30 分钟 K + 60m 聚合（minute_macd rebuild_history / rebuild_60m）
* financial : 估值 PE/PB + 股息率（valuation_sync all_market force）
"""
from __future__ import annotations

import logging
import os
import time
from typing import Any, Callable, Dict, List, Optional

logger = logging.getLogger(__name__)

# target -> (展示名, 是否高耗时/需收盘后)
REBUILD_TARGETS: Dict[str, Dict[str, Any]] = {
    "indexes":   {"label": "大盘指数日K", "slow": False, "after_close": False,
                  "desc": "8 只宽基指数日K（上证/深成/创业板等）强制重拉"},
    "stocks":    {"label": "个股证券列表", "slow": False, "after_close": False,
                  "desc": "刷新全市场证券主数据缓存（tickers-list）"},
    "sectors":   {"label": "板块成分+K线", "slow": True, "after_close": False,
                  "desc": "全量板块成分股与板块指数日K"},
    "daily":     {"label": "个股日K", "slow": True, "after_close": False,
                  "desc": "全市场个股日K强制全量重灌（耗时长）"},
    "weekly":    {"label": "个股周K", "slow": True, "after_close": False,
                  "desc": "全市场个股周K强制全量重灌"},
    "monthly":   {"label": "个股月K", "slow": True, "after_close": False,
                  "desc": "全市场个股月K强制全量重灌"},
    "min30":     {"label": "30分钟K（含60m）", "slow": True, "after_close": False,
                  "desc": "自选股 30m K 全量重建 + 60m 聚合重建"},
    "financial": {"label": "财务估值(PE/PB/股息)", "slow": True, "after_close": True,
                  "desc": "全市场 PE/PB/股息率批量重算写库（建议收盘后）"},
}


def is_valid_target(target: str) -> bool:
    return target in REBUILD_TARGETS


def _ok(note: str, **counts) -> Dict[str, Any]:
    return {"ok": True, "note": note, **counts}


def _rebuild_indexes(cfg, svc, **kw) -> Dict[str, Any]:
    from .sync import sync_major_indexes
    r = sync_major_indexes(cfg=cfg, force=True)
    return _ok(f"指数同步：{r.get('synced', 0)} 拉齐 / "
               f"{r.get('failed', 0)} 失败", raw=r)


def _rebuild_stocks(cfg, svc, **kw) -> Dict[str, Any]:
    # ths.get_stock_list 首次带 --refresh-cache 刷新 tickers-cache.json
    lst = svc.market.ths.get_stock_list()
    return _ok(f"证券列表刷新：{len(lst or [])} 只", count=len(lst or []))


def _rebuild_sectors(cfg, svc, **kw) -> Dict[str, Any]:
    from .sync import sync_sector_constituents, sync_sector_kline
    db = svc.market.db
    metas = db.get_sector_meta(active_only=True) or []
    n_const = n_kl = 0
    for row in metas:
        code = row[0]
        try:
            r = sync_sector_constituents(code, cfg=cfg)
            n_const += int((r or {}).get("n", 0) or 0)
        except Exception as e:  # noqa: BLE001
            logger.debug(f"[rebuild sectors] {code} 成分失败: {str(e)[:60]}")
    try:
        r = sync_sector_kline(cfg=cfg)
        n_kl = int((r or {}).get("synced", 0) or 0)
    except Exception as e:  # noqa: BLE001
        logger.debug(f"[rebuild sectors] K线失败: {str(e)[:60]}")
    return _ok(f"板块重建：{len(metas)} 板块 / 成分 {n_const} / K线 {n_kl}",
               sectors=len(metas), constituents=n_const, kline=n_kl)


def _rebuild_period(period: str):
    def _fn(cfg, svc, **kw):
        from .sync import sync_market
        days = int(kw.get("days") or 365)
        force = bool(kw.get("force", True))
        r = sync_market(periods=[period], days=days, force=force, cfg=cfg)
        return _ok(f"{period} 全量同步完成：{str(r)[:120]}", raw=r)
    return _fn


def _rebuild_min30(cfg, svc, **kw) -> Dict[str, Any]:
    # W596：minute-macd 已全量 Rust 化，经 CZSC_MI_CLI 直连 Rust 重建。
    import os
    import subprocess
    cli = os.environ.get("CZSC_MI_CLI") or ""
    if not cli or not os.access(cli, os.X_OK):
        return _ok("30m 重建失败：未配置 CZSC_MI_CLI（Rust 原生入口）", ok=False)
    outs = []
    for action in ("rebuild", "rebuild-60m"):
        r = subprocess.run([cli, "minute-macd", action], capture_output=True, text=True, timeout=900)
        outs.append((r.stdout or r.stderr or "").strip()[:160])
    return _ok(f"30m 重建：{outs[0][:80]}；60m：{outs[1][:80]}",
               min30=outs[0], min60=outs[1])


def _rebuild_financial(cfg, svc, **kw) -> Dict[str, Any]:
    from .valuation_sync import sync_valuations
    skip_div = bool(kw.get("skip_dividend", False))
    r = sync_valuations(cfg=cfg, all_market=True, force=True,
                        skip_dividend=skip_div, limit=kw.get("limit"))
    return _ok(f"财务估值同步：{str(r)[:160]}", raw=r)


_DISPATCH: Dict[str, Callable[..., Dict[str, Any]]] = {
    "indexes": _rebuild_indexes,
    "stocks": _rebuild_stocks,
    "sectors": _rebuild_sectors,
    "daily": _rebuild_period("daily"),
    "weekly": _rebuild_period("weekly"),
    "monthly": _rebuild_period("monthly"),
    "min30": _rebuild_min30,
    "financial": _rebuild_financial,
}


def run_rebuild(target: str, *, cfg=None, progress_cb=None,
                days: Optional[int] = None, limit: Optional[int] = None,
                force: bool = True, skip_dividend: bool = False) -> Dict[str, Any]:
    """执行单项重建，返回结构化结果；异常不抛出，转为 ok=False。"""
    t0 = time.time()
    if not is_valid_target(target):
        return {"ok": False, "note": f"未知重建目标：{target!r}",
                "elapsed": 0.0}
    if cfg is None:
        from ..config import load_config
        cfg = load_config()
    try:
        from .analyze import AnalysisService
        svc = AnalysisService(cfg)
        fn = _DISPATCH[target]
        result = fn(cfg, svc, days=days, limit=limit,
                    force=force, skip_dividend=skip_dividend)
    except Exception as e:  # noqa: BLE001
        logger.exception(f"[data_rebuild] {target} 失败")
        result = {"ok": False, "note": f"重建失败：{str(e)[:160]}"}
    result.setdefault("target", target)
    result["elapsed"] = round(time.time() - t0, 2)
    if progress_cb:
        try:
            progress_cb(1, 1, f"重建 {REBUILD_TARGETS[target]['label']} 完成")
        except Exception:  # noqa: BLE001
            pass
    return result


__all__ = ["REBUILD_TARGETS", "is_valid_target", "run_rebuild"]

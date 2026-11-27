"""W186：扫描报告详情 PE/PB 为空根治测试。

根因：W36 把扫描链 fill_financial 置 False（禁止在线补财务），而本地
stock_financial_data 库大面积缺 PE/PB，且原补齐触发条件仅看 roe——
库内有 roe 但 PE/PB 为 NULL 时永远不补。

改动：扫描链放开 fill_financial=True；补齐条件扩展为缺 PE/PB 也触发；
补齐时合并而非整替换，不洗掉库内已有字段。

所有用例零网络，用 fake service。
"""
from __future__ import annotations


class _Ths:
    """可控在线估值/指标返回。"""
    def __init__(self, val=None, ind=None):
        self.val = val if val is not None else {}
        self.ind = ind if ind is not None else {}
        self.calls = 0

    def get_financial(self, symbol):
        self.calls += 1
        return self.val

    def get_indicators(self, symbol):
        self.calls += 1
        return self.ind

    def get_index_daily(self, *a, **k):
        raise RuntimeError("offline")


class _DB:
    def __init__(self, fin=None):
        self.fin = fin if fin is not None else {}
        self.saved = []

    def get_financial(self, code):
        return self.fin

    def set_financial(self, code, report_date, **kwargs):
        self.saved.append((code, report_date, kwargs))


class _Sector:
    def get_industry(self, code, primary=None):
        return {"name": "未知", "score": None, "up": None}


def _svc(fin, val, ind):
    from mystery.services.analyze import AnalysisService
    svc = AnalysisService.__new__(AnalysisService)
    svc.market = type("M", (), {})()
    svc.market.ths = _Ths(val, ind)
    svc.market.db = _DB(fin)
    svc.sector = _Sector()
    return svc


def test_missing_pe_with_roe_triggers_fill_and_pepb_present():
    """回归核心：库内有 roe 但 PE/PB 为 None → 必须触发补齐且 PE/PB 出值。"""
    from mystery.services.analyze import AnalysisService
    fin = {"roe": 6.5, "PE": None, "PB": None, "report_date": "2026-1"}
    val = {"pe": 18.4, "pb": 2.31}
    ind = {}  # 指标在线失败
    svc = _svc(fin, val, ind)
    ctx = AnalysisService.build_market_context(
        svc, "600519.SH", fill_financial=True)
    assert ctx.financial.get("PE") == 18.4
    assert ctx.financial.get("PB") == 2.31
    assert svc.market.ths.calls == 2  # get_financial + get_indicators


def test_fill_merges_without_wiping_existing_fields():
    """补齐时在线缺项不得洗掉库内已有字段（net_profit/eps_ttm/roe）。"""
    from mystery.services.analyze import AnalysisService
    fin = {"roe": 6.5, "net_profit": 1e9, "eps_ttm": 3.2,
           "PE": None, "PB": None, "report_date": "2026-1"}
    val = {"pe": 18.4, "pb": 2.31}
    ind = {}  # 在线无 roe
    svc = _svc(fin, val, ind)
    ctx = AnalysisService.build_market_context(
        svc, "600519.SH", fill_financial=True)
    assert ctx.financial.get("PE") == 18.4
    assert ctx.financial.get("PB") == 2.31
    assert ctx.financial.get("roe") == 6.5          # 库内旧值保留
    assert ctx.financial.get("net_profit") == 1e9   # 不被洗掉
    assert ctx.financial.get("eps_ttm") == 3.2


def test_fill_false_still_skips_online():
    """W36 契约保留：参数 False 时不外呼（只改扫描链调用点，不改此语义）。"""
    from mystery.services.analyze import AnalysisService
    svc = _svc({}, {"pe": 1, "pb": 1}, {"roe": 1})
    ctx = AnalysisService.build_market_context(
        svc, "600519.SH", fill_financial=False)
    assert svc.market.ths.calls == 0
    assert ctx.financial in (None, {})


def test_scan_chain_passes_fill_true():
    """扫描链两个调用点均已放开 fill_financial=True。"""
    import inspect
    import mystery.services.scan as scanmod
    src = inspect.getsource(scanmod)
    # 批量预取与线程池 worker 两处都必须为 True
    assert src.count("fill_financial=True") >= 2
    assert "fill_financial=False" not in src


def test_cli_batch_passes_fill_true():
    import inspect
    import mystery.apps.cli as climod
    src = inspect.getsource(climod)
    assert "fill_financial=True" in src

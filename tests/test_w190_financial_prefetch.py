"""W190 治本：扫描前批量预取财务入库 + 扫描链跳过逐票外呼。

零网络单测：fake svc（ths/db），验证
1) prefetch_financials 批量拉 PE/PB 写库（COALESCE 不洗 roe）；
2) prefetch_enabled 开关（env 0/false 关闭）；
3) build_market_context 在 cfg._w190_fin_prefetched=True 时不外呼 roe；
4) 未预取时仍逐票补齐（W186 行为不回归）。
"""
from __future__ import annotations

import pytest


class _Ths:
    def __init__(self, vals=None):
        self.vals = vals or {}   # {thscode: {pe_ttm, pb_mrq}}
        self.calls = []

    def _to_ths_code(self, c):
        return c

    def _latest_report_quarters(self, n):
        return ["2026-3"]

    def _run_fuyao(self, argv, timeout=90):
        self.calls.append(argv)
        # 真实 ths._run_fuyao 返回已解析的 list[{thscode,...}]
        items = []
        for tc, rec in self.vals.items():
            items.append({"thscode": tc, "pe_ttm": rec.get("pe_ttm"),
                          "pb_mrq": rec.get("pb_mrq")})
        return items

    def get_financial(self, symbol):
        self.calls.append(("get_financial", symbol))
        return {"pe": 18.4, "pb": 2.31}

    def get_indicators(self, symbol):
        self.calls.append(("get_indicators", symbol))
        return {"roe": 6.5}


class _DB:
    def __init__(self, fin=None):
        self.fin = fin or {}
        self.saved = []

    def get_financial(self, code):
        return self.fin

    def set_financial(self, code, report_date, **kwargs):
        self.saved.append((code, report_date, kwargs))


class _Sector:
    def get_industry(self, code, primary=None):
        return {"name": "未知", "score": None, "up": None}


def _svc(vals=None, fin=None):
    from mystery.services.analyze import AnalysisService
    svc = AnalysisService.__new__(AnalysisService)
    svc.cfg = {}
    svc.market = type("M", (), {})()
    svc.market.ths = _Ths(vals)
    svc.market.db = _DB(fin)
    svc.sector = _Sector()
    return svc


def test_prefetch_writes_pe_pb_to_db():
    from mystery.services.financial_prefetch import prefetch_financials
    vals = {"600519.SH": {"pe_ttm": 18.4, "pb_mrq": 2.31},
            "000858.SZ": {"pe_ttm": 25.0, "pb_mrq": 4.2}}
    svc = _svc(vals)
    out = prefetch_financials(svc, ["600519.SH", "000858.SZ"])
    assert out["ok"] is True
    assert out["valuation_n"] == 2
    assert out["updated"] == 2
    assert len(svc.market.db.saved) == 2
    codes_saved = {r[0] for r in svc.market.db.saved}
    assert codes_saved == {"600519.SH", "000858.SZ"}
    # 写库只含 PE/PB，无 roe（不洗库内已有）
    for _, _, kw in svc.market.db.saved:
        assert "pe" in kw and "pb" in kw
        assert "roe" not in kw


def test_prefetch_disabled_by_env(monkeypatch):
    from mystery.services.financial_prefetch import prefetch_enabled
    monkeypatch.delenv("MYSTERY_SCAN_PREFETCH_FIN", raising=False)
    assert prefetch_enabled() is True
    monkeypatch.setenv("MYSTERY_SCAN_PREFETCH_FIN", "0")
    assert prefetch_enabled() is False
    monkeypatch.setenv("MYSTERY_SCAN_PREFETCH_FIN", "false")
    assert prefetch_enabled() is False


def test_prefetched_flag_skips_online_fill():
    """cfg 标志为真时，即使缺 PE/PB/roe 也不外呼（只读库内缓存）。"""
    from mystery.services.analyze import AnalysisService
    svc = _svc()
    svc.cfg = {"_w190_fin_prefetched": True}
    fin = {"roe": None, "PE": None, "PB": None, "report_date": "2026-1"}
    svc.market.db.fin = fin
    ctx = AnalysisService.build_market_context(svc, "600519.SH",
                                               fill_financial=True)
    # 未触发 get_financial/get_indicators
    assert svc.market.ths.calls == []
    assert ctx.financial.get("PE") is None  # 保持库内值（缺）


def test_no_prefetch_flag_still_fills(monkeypatch):
    """未预取时保持 W186 行为：缺 PE/PB 触发逐票补齐。"""
    from mystery.services.analyze import AnalysisService
    svc = _svc()
    svc.cfg = {}
    fin = {"roe": 6.5, "PE": None, "PB": None, "report_date": "2026-1"}
    svc.market.db.fin = fin
    ctx = AnalysisService.build_market_context(svc, "600519.SH",
                                               fill_financial=True)
    assert ctx.financial.get("PE") == 18.4
    assert ctx.financial.get("PB") == 2.31
    assert len(svc.market.ths.calls) >= 2


def test_num_helper():
    from mystery.services.financial_prefetch import _num
    assert _num(18.4) == 18.4
    assert _num("2.31") == 2.31
    assert _num(None) is None
    assert _num("") is None
    assert _num("bad") is None

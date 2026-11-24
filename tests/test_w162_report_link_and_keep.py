"""W162 单测：

1. 台账「Excel下载」列在缺 job 专属落盘文件时，回退到真实日报 Excel 静态直链，
   而不是跳回报告详情页（用户反馈：下载链接指向的依然是报告详情页）。
2. 后台台账最多保留 10 条（用户要求限制为最多 10 个）。
"""
from __future__ import annotations

import os
import sys
from pathlib import Path

import pytest

ROOT = Path(__file__).resolve().parents[1]
if str(ROOT) not in sys.path:
    sys.path.insert(0, str(ROOT))


def _row(jid=117):
    return {
        "key": "bg_1", "job_id": jid, "task": "全部自选股", "status": "✅ 完成",
        "date": "2026-11-24", "scope": "自选", "ok": 249, "fail": 0,
        "elapsed": "42.5s", "started": "11-24 22:49", "note": "",
        "has_result": True,
    }


# ---------------------------------------------------------------- 日报回退
def test_daily_report_path_finds_latest(monkeypatch, tmp_path):
    pytest.importorskip("streamlit")
    from mystery.apps.web.views import scan as S
    monkeypatch.setattr("mystery.config.output_dir", lambda cfg=None: str(tmp_path))
    (tmp_path / "每日股票分析报告_20261123.xlsx").write_bytes(b"old")
    newer = tmp_path / "每日股票分析报告_20261124.xlsx"
    newer.write_bytes(b"new")
    os.utime(newer, (2_000_000_000, 2_000_000_000))
    got = S._daily_report_path()
    assert got and got.endswith("每日股票分析报告_20261124.xlsx")


def test_daily_report_path_excludes_replay(monkeypatch, tmp_path):
    pytest.importorskip("streamlit")
    from mystery.apps.web.views import scan as S
    monkeypatch.setattr("mystery.config.output_dir", lambda cfg=None: str(tmp_path))
    (tmp_path / "每日股票分析报告_回放_20260114.xlsx").write_bytes(b"replay")
    assert S._daily_report_path() is None


def test_daily_report_path_empty(monkeypatch, tmp_path):
    pytest.importorskip("streamlit")
    from mystery.apps.web.views import scan as S
    monkeypatch.setattr("mystery.config.output_dir", lambda cfg=None: str(tmp_path))
    assert S._daily_report_path() is None


# ---------------------------------------------------------------- 台账 resolver 回退
def _excel_resolver_from_html(html):
    """从渲染后的 HTML 抽取 Excel 下载列 href（第二个 <a>）。"""
    import re
    links = re.findall(r'<a href="([^"]+)"', html)
    return links[1] if len(links) >= 2 else None


def test_ledger_excel_links_to_daily_report(monkeypatch, tmp_path):
    pytest.importorskip("streamlit")
    """核心回归：无 job 专属报告但有日报时，Excel 列必须是 /reports/ 直链而非详情页。"""
    from mystery.apps.web.views import components as C
    from mystery.apps.web.views import scan as S
    monkeypatch.setattr("mystery.config.output_dir", lambda cfg=None: str(tmp_path))
    (tmp_path / "每日股票分析报告_20261124.xlsx").write_bytes(b"x")

    def _resolver(jid):
        import os as _os
        from urllib.parse import quote
        path = S._report_path_of(int(jid)) or S._daily_report_path()
        if path:
            return f"/reports/{quote(_os.path.basename(path))}", "Excel⬇"
        return "?scan_job=x", "生成Excel↗"

    html = C.merged_ledger_html([_row()], at_tok="tok", excel_resolver=_resolver)
    href = _excel_resolver_from_html(html)
    assert href is not None and href.startswith("/reports/"), href
    from urllib.parse import unquote
    assert "每日股票分析报告" in unquote(href)
    assert "scan_job=" not in href, "Excel 列不应回退到报告详情页"
    assert " download" in html, "静态 xlsx 直链应带 download 属性"


def test_ledger_excel_falls_back_to_detail_only_when_no_excel(monkeypatch, tmp_path):
    pytest.importorskip("streamlit")
    """真的一份 Excel 都没有时，才最后兜底详情页。"""
    from mystery.apps.web.views import components as C
    from mystery.apps.web.views import scan as S
    monkeypatch.setattr("mystery.config.output_dir", lambda cfg=None: str(tmp_path))

    def _resolver(jid):
        import os as _os
        from urllib.parse import quote
        path = S._report_path_of(int(jid)) or S._daily_report_path()
        if path:
            return f"/reports/{quote(_os.path.basename(path))}", "Excel⬇"
        return "?scan_job=117", "生成Excel↗"

    html = C.merged_ledger_html([_row()], at_tok="tok", excel_resolver=_resolver)
    href = _excel_resolver_from_html(html)
    assert href and href.startswith("?scan_job=")


# ---------------------------------------------------------------- 保留上限
def test_log_keep_is_ten():
    from mystery.services.bg_task_log import LOG_KEEP
    assert LOG_KEEP == 10


def test_prune_keeps_ten(tmp_path):
    from mystery.services import bg_task_log as btl
    db = str(tmp_path / "t.db")
    for i in range(25):
        btl.log_start(db, f"id{i:02d}", f"任务{i}")
    btl.prune(db, btl.LOG_KEEP)
    rows = btl.recent(db, limit=50)
    assert len(rows) == 10

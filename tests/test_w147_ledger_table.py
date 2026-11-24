"""W147 单测：统一台账必须是真正的 HTML <table>，且含详情/Excel 两个链接列。"""
import sys
from pathlib import Path

# 让测试可独立运行：把仓库根加入 sys.path
ROOT = Path(__file__).resolve().parents[1]
if str(ROOT) not in sys.path:
    sys.path.insert(0, str(ROOT))

from mystery.apps.web.views.components import merged_ledger_html  # noqa: E402


def _row(jid=117, has_result=True):
    return {
        "key": "bg_1", "job_id": jid, "task": "全市场扫描", "status": "✅ 完成",
        "date": "2026-11-17", "scope": "全市场", "ok": 120, "fail": 3,
        "elapsed": "42.5s", "started": "11-17 22:49", "note": "",
        "has_result": has_result,
    }


def test_outputs_real_html_table():
    html = merged_ledger_html([_row()])
    assert "<table" in html and "</table>" in html
    assert "<thead>" in html and "<tbody>" in html and "<tr>" in html
    # 表头含两个链接列
    assert "报告详情" in html and "Excel下载" in html


def test_detail_link_present_with_token():
    html = merged_ledger_html([_row(jid=117)], at_tok="abc123")
    assert "scan_job=117" in html
    assert "at=abc123" in html
    assert "报告详情↗" in html
    assert 'target="_blank"' in html


def test_excel_direct_link_when_resolver_returns_path():
    html = merged_ledger_html(
        [_row(jid=117)],
        excel_resolver=lambda jid: ("/reports/%E6%89%AB%E6%8F%8F_job117.xlsx", "Excel⬇"),
    )
    assert "/reports/" in html and "job117.xlsx" in html
    assert "Excel⬇" in html
    assert " download" in html  # 静态 xlsx 直链应带 download 属性


def test_excel_fallback_to_detail_when_no_report():
    html = merged_ledger_html([_row(jid=99)], at_tok="tok",
                              excel_resolver=lambda jid: None)
    assert "生成Excel↗" in html
    assert "scan_job=99" in html


def test_no_result_row_has_no_links():
    html = merged_ledger_html([_row(has_result=False)])
    # 失败/中断留痕行：详情/Excel 列显示 —
    assert "报告详情↗" not in html
    assert "Excel⬇" not in html
    assert "生成Excel↗" not in html


def test_html_escaping():
    html = merged_ledger_html([{**_row(), "task": "<script>x</script>", "note": "<b>x</b>"}])
    assert "<script>" not in html
    assert "&lt;script&gt;" in html


def test_multiple_rows_and_limit_respected():
    rows = [_row(jid=i) for i in (117, 119, 120)]
    html = merged_ledger_html(rows)
    # 每行两个链接（详情 + Excel回退）都带 scan_job → 3 行共 6 次
    assert html.count("scan_job=") == 6
    assert html.count("报告详情↗") == 3
    assert html.count("<tr>") == 4  # 1 表头行 + 3 数据行

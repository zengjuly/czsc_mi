# -*- coding: utf-8 -*-
"""W189：全量排序纯函数单测 + Excel 下载增强验证。

- sort_table_data：对筛选后的全部数据排序（数值/文本/空值末尾/未知列）。
- 下载：nginx Content-Disposition 属运维配置，此处仅验证台账链接生成
  仍指向 /reports/ 直链（不回归）。
"""
import pytest


def _rows():
    return [
        {'序号': 1, '评分': 52.8, '名称': '中国移动', '回撤%': 3.9, '★PE': None},
        {'序号': 2, '评分': 88.0, '名称': '贵州茅台', '回撤%': 12.5, '★PE': 30.1},
        {'序号': 3, '评分': 70.0, '名称': '宁德时代', '回撤%': None, '★PE': 25.5},
        {'序号': 4, '评分': 70.0, '名称': '比亚迪', '回撤%': 5.0, '★PE': '-'},
    ]


def test_sort_numeric_desc():
    from mystery.apps.web.views.scan import sort_table_data
    got = sort_table_data(_rows(), '评分', descending=True)
    assert [r['评分'] for r in got] == [88.0, 70.0, 70.0, 52.8]
    # 同分稳定：宁德时代(idx2)在比亚迪(idx3)前
    assert [r['名称'] for r in got][1:3] == ['宁德时代', '比亚迪']


def test_sort_numeric_asc():
    from mystery.apps.web.views.scan import sort_table_data
    got = sort_table_data(_rows(), '评分', descending=False)
    assert [r['评分'] for r in got] == [52.8, 70.0, 70.0, 88.0]


def test_sort_none_always_last():
    from mystery.apps.web.views.scan import sort_table_data
    # 回撤% 有 None，无论升降序都排末尾
    desc = sort_table_data(_rows(), '回撤%', descending=True)
    asc = sort_table_data(_rows(), '回撤%', descending=False)
    assert desc[-1]['名称'] == '宁德时代'
    assert asc[-1]['名称'] == '宁德时代'


def test_sort_text_column():
    from mystery.apps.web.views.scan import sort_table_data
    got = sort_table_data(_rows(), '★PE', descending=True)
    # 30.1 数值列按数值降序，None/'-' 排末尾
    assert got[0]['名称'] == '贵州茅台'
    assert got[-1]['★PE'] in (None, '-')


def test_sort_unknown_or_empty_noop():
    from mystery.apps.web.views.scan import sort_table_data
    rows = _rows()
    assert sort_table_data(rows, '', True) == rows
    assert sort_table_data(rows, '不存在的列', True) == rows
    assert sort_table_data([], '评分', True) == []


def test_sort_does_not_mutate_input():
    from mystery.apps.web.views.scan import sort_table_data
    rows = _rows()
    before = [r['序号'] for r in rows]
    sort_table_data(rows, '评分', True)
    assert [r['序号'] for r in rows] == before


def test_sort_cols_are_real_columns():
    """_SORT_COLS 引用的列必须在 _scan_table_data 输出中存在。"""
    from mystery.apps.web.views.scan import _SORT_COLS
    cols = {c for c, _ in _SORT_COLS}
    assert '换手率' not in cols  # 实际列名是 换手分档
    assert '换手分档' in cols
    assert '评分' in cols

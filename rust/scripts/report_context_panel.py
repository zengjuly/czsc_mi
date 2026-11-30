#!/usr/bin/env python3
"""W231 扫描报告详情「板块分析页」桥接：复用生产已生成的 Excel 报告三个分析 sheet。

原版 ?scan_job=ID 详情页在结果大表上方渲染三个只读区块：
  📊 各大指数研判 / 🏭 行业板块研判（含强相关个股） / 🔍 六门闩诊断
这三个区块的数据在生产 Excel 报告的「各大指数」「行业板块」「三振诊断」
三个工作表里已经原样落盘（日报 CLI 同源）。本脚本不重算、不改判，只把这三张
sheet 原样读成 JSON，交 Rust server 转发给前端展示——保证网页所见与用户下载的
Excel 完全一致，零口径偏差。

用法：
  python report_context_panel.py context <job_id>
    选该 job 最新一份 xlsx（扫描报告_job{id}_*.xlsx，按日期倒序），输出：
    {"ok":true,"job_id":..,"report":"..","report_date":"..",
     "indexes":{"columns":[..],"rows":[[..]..]},
     "sectors":{"columns":[..],"rows":[[..]..]},
     "related":{"columns":[..],"rows":[[..]..]},
     "diag":{"columns":[..],"rows":[[..]..]}}
"""
from __future__ import annotations

import glob
import json
import os
import sys
from pathlib import Path

OUT_DIR = Path(os.environ.get("MYSTERY_OUTPUT_DIR", "/home/ubuntu/stock/output"))


def _sheet_table(ws) -> dict:
    """read_only worksheet → {columns, rows}；保留原始值，空值统一 None→""。"""
    it = ws.iter_rows(values_only=True)
    try:
        header = next(it)
    except StopIteration:
        return {"columns": [], "rows": []}
    columns = [("" if c is None else str(c)) for c in header]
    # 去掉尾部空列名
    while columns and columns[-1] == "":
        columns.pop()
    width = len(columns) if columns else len(header)
    rows = []
    for r in it:
        if r is None:
            continue
        vals = [("" if v is None else v) for v in list(r)[:width]]
        # 全空行跳过
        if all((v == "" or v is None) for v in vals):
            continue
        rows.append(vals)
    return {"columns": columns, "rows": rows}


def cmd_context(job_id: str) -> int:
    try:
        jid = int(job_id)
    except (TypeError, ValueError):
        print(json.dumps({"ok": False, "error": "bad job_id"}, ensure_ascii=False))
        return 0
    if jid <= 0:
        print(json.dumps({"ok": False, "error": "bad job_id"}, ensure_ascii=False))
        return 0

    pattern = str(OUT_DIR / f"扫描报告_job{jid}_*.xlsx")
    files = sorted(glob.glob(pattern), reverse=True)
    if not files:
        print(json.dumps({"ok": False, "error": "no report", "job_id": jid}, ensure_ascii=False))
        return 0
    path = files[0]
    name = os.path.basename(path)
    date_part = name.rsplit("_", 1)[-1].removesuffix(".xlsx") if "_" in name else ""

    try:
        import openpyxl
    except Exception as exc:  # noqa: BLE001
        print(json.dumps({"ok": False, "error": f"openpyxl: {exc}"}, ensure_ascii=False))
        return 0

    try:
        wb = openpyxl.load_workbook(path, read_only=True, data_only=True)
        tables = {}
        for key, sheet in (("indexes", "各大指数"), ("sectors", "行业板块"),
                           ("diag", "三振诊断")):
            tables[key] = _sheet_table(wb[sheet]) if sheet in wb.sheetnames else {"columns": [], "rows": []}

        # 行业板块 sheet：前 14 列是板块研判区；第 15 行起是强相关个股
        # 明细区（表头：板块/强相关个股/代码/相关系数/...，占位在研判区之后）。
        # 用「第 1 列出现非 ths_ 板块代码且第 2 列是股票名」识别明细区起点。
        sec = tables["sectors"]
        split = len(sec["rows"])
        for i, row in enumerate(sec["rows"]):
            c0 = str(row[0]) if row else ""
            c1 = str(row[1]) if len(row) > 1 else ""
            if c0 and not c0.startswith("ths_") and c1 and c0 == "板块":
                split = i
                break
            # 明细区第一列是板块代码 ths_*，第二列是股票名，第 3 列是股票代码
            if len(row) >= 3 and str(row[0]).startswith("ths_") and "." in str(row[2]):
                split = i
                break
        sec_rows = sec["rows"][:split]
        rel_rows = sec["rows"][split:]
        tables["sectors"] = {"columns": sec["columns"], "rows": sec_rows}
        # 明细区仅保留第 3 列为股票代码（dddddd.SH/SZ/BJ）的真实行，
        # 顺带滤掉子表头行与空行。
        import re as _re
        _code_re = _re.compile(r"^\d{6}\.(SH|SZ|BJ)$")
        rel_clean = [r[:7] for r in rel_rows
                     if len(r) >= 3 and _code_re.match(str(r[2]).strip())]
        tables["related"] = {
            "columns": ["板块", "强相关个股", "代码", "相关系数", "本期已分析", "评分", "吸筹"],
            "rows": rel_clean,
        }
        wb.close()
    except Exception as exc:  # noqa: BLE001
        print(json.dumps({"ok": False, "error": f"read xlsx: {exc}", "report": name},
                         ensure_ascii=False))
        return 0

    out = {"ok": True, "job_id": jid, "report": name, "report_date": date_part}
    out.update(tables)
    print(json.dumps(out, ensure_ascii=False))
    return 0


def main() -> int:
    if len(sys.argv) < 3:
        print(json.dumps({"ok": False, "error": "usage: context <job_id>"}, ensure_ascii=False))
        return 0
    cmd = sys.argv[1]
    if cmd == "context":
        return cmd_context(sys.argv[2])
    print(json.dumps({"ok": False, "error": f"unknown cmd {cmd}"}, ensure_ascii=False))
    return 0


if __name__ == "__main__":
    sys.exit(main())

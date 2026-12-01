#!/usr/bin/env python3
# -*- coding: utf-8 -*-
"""W254 指数/板块「研判详情」桥接：复用原版只读研判函数，口径零偏差。

原版网页对指数走 ``index_analysis.analyze_index``、对板块走
``sector_analysis.analyze_sector``（真实板块指数 K 线 + 强度分 + 吸筹 + 强相关个股）。
Rust 早期只暴露轻量 ``analyze_daily`` 技术分析，缺这层研判详情。本脚本只做白名单分发，
不重复实现任何计算逻辑，全部调用原版同一函数（与日报 Excel/HTML 板块区块同口径）。

用法（stdout 恒单行 JSON）：
  python market_detail_panel.py sector <code> [name]   板块研判（analyze_sector）
  python market_detail_panel.py index  <code> [name]   指数研判（analyze_index）
"""
from __future__ import annotations

import json
import os
import sys
from pathlib import Path

REPO = Path(os.environ.get("MYSTERY_REPO_DIR", "/home/ubuntu/stock/czsc_mi"))
sys.path.insert(0, str(REPO))


def _out(data: dict, ok: bool = True, error: str = "") -> int:
    sys.stdout.write(json.dumps(
        {"ok": ok, "data": data, "error": str(error or "")},
        ensure_ascii=False, default=str))
    return 0 if ok else 1


def cmd_sector(code: str, name: str) -> int:
    from mystery.config import load_config
    from mystery.services.sector_analysis import analyze_sector
    from mystery.store.db import MysteryDB

    db = MysteryDB()
    try:
        opts = {}
        try:
            from mystery.services import runtime_settings as rts
            opts = rts.sector_options_normalized()
        except Exception:
            pass
        top_n = int(opts.get("top_n", 8))
        corr_window = int(opts.get("corr_window", 60))
        result = analyze_sector(db, code, name, top_n=top_n, corr_window=corr_window)
        return _out(result, ok=bool(result.get("has_data")),
                    error="" if result.get("has_data") else "板块 K 线不足或无数据")
    except Exception as exc:  # noqa: BLE001
        return _out({}, ok=False, error=str(exc)[:300])


def cmd_index(code: str, name: str) -> int:
    from mystery.config import load_config
    from mystery.services.analyze import AnalysisService
    from mystery.services.index_analysis import analyze_index

    svc = AnalysisService(load_config())
    result = analyze_index(svc.market, name or code, code)
    return _out(result, ok=bool(result.get("has_data")),
                error="" if result.get("has_data") else "指数 K 线不足或无数据")


def main() -> int:
    if len(sys.argv) < 3:
        return _out({}, ok=False, error="usage: market_detail_panel.py sector|index <code> [name]")
    cmd, code = sys.argv[1], sys.argv[2].strip()
    name = sys.argv[3].strip() if len(sys.argv) > 3 else ""
    if cmd == "sector":
        return cmd_sector(code, name)
    if cmd == "index":
        return cmd_index(code, name)
    return _out({}, ok=False, error=f"unknown cmd: {cmd}")


if __name__ == "__main__":
    main()

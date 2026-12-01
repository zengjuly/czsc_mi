#!/usr/bin/env python3
"""W252 个股分析实时完整 payload 桥接：复用原版 analyze_one_stock 现算。

解决"个股分析必须先跑一次全量扫描才能看完整明细"的问题：
原版 view_stock 的「分析」按钮本来就是 analyze_one_stock(code) 实时计算，
Rust 重构早期退化为读 scan_results 快照（latest_payload），未扫过的股票无明细。
本桥接恢复原版实时口径：任意标的即时产出与扫描快照完全同构的 8 区 payload，
口径零偏差（复用同一 MysteryLogic / pipeline / czsc）。

用法：
  python analyze_live_panel.py analyze <symbol> [include_detail=1]
    输出 {"ok":true,"symbol":...,"payload":{...完整 payload...}}
"""
from __future__ import annotations

import json
import os
import sys
from pathlib import Path

REPO = Path(os.environ.get("MYSTERY_REPO_DIR", "/home/ubuntu/stock/czsc_mi"))
sys.path.insert(0, str(REPO))


def cmd_analyze(symbol: str, include_detail: bool = True) -> int:
    from mystery.services.analyze import analyze_one_stock

    try:
        r = analyze_one_stock(symbol, include_detail=include_detail, use_cache=False)
        d = r.to_dict() if hasattr(r, "to_dict") else r
        # 与 stock/full 一致：现算吸筹挂到顶层（口径零偏差）
        try:
            from mystery.core.accumulation import accumulation_from_result
            acc = accumulation_from_result(d, name=d.get("name") or "")
            if acc:
                d["accumulation"] = acc
        except Exception:  # noqa: BLE001
            pass
        print(json.dumps(
            {"ok": True, "symbol": symbol, "found": True, "payload": d},
            ensure_ascii=False, default=str,
        ))
    except Exception as exc:  # noqa: BLE001
        print(json.dumps(
            {"ok": False, "symbol": symbol, "found": False, "error": str(exc)[:300]},
            ensure_ascii=False,
        ))
    return 0


def main() -> int:
    if len(sys.argv) < 3:
        print(json.dumps({"ok": False, "error": "usage: analyze_live_panel.py analyze <symbol>"}))
        return 0
    cmd = sys.argv[1]
    symbol = sys.argv[2].strip()
    if cmd == "analyze":
        detail = (sys.argv[3] != "0") if len(sys.argv) > 3 else True
        return cmd_analyze(symbol, detail)
    print(json.dumps({"ok": False, "error": f"unknown cmd: {cmd}"}))
    return 0


if __name__ == "__main__":
    main()

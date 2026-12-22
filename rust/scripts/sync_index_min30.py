#!/usr/bin/env python3
# -*- coding: utf-8 -*-
# W579_SECTOR: 板块分钟K线接入(通达信源)
"""sync_index_min30.py — 指数与恒生科技ETF的30分钟K构建（同个股 min30 处理）。

复用个股分钟链路的现成模块，不引入新表、不改 Rust：
  - mystery.store._repos.min30_repo.Min30Repo  → stock_kline_min30(code,period,dt,...)
  - mystery.adapters.minute_source.aggregate_60min → 30m 本地聚合 60m
  - mystery.core.macd.macd / summarize          → MACD(12,26,9) 状态
  - macd_state 表                               → 30m/60m MACD 状态（analyze_payload 消费）

数据源分流（关键）：
  - 指数: /api/index/all?code=<sh000001|sz399001...>&type=minute30&limit=200
          （tdx-web 对指数必须用此接口；/api/kline-history 的 SH000001 返回乱序垃圾数据）
  - ETF/个股: /api/kline-history?code=<6位>&type=minute30&limit=200
  两者价格均放大 1000 倍，统一 /1000 还原。

存储 code 格式与个股一致（点后缀）：指数 000001.SH / ETF 513130.SH。

CLI:
  --dry-run           仅预览，不写库
  --status            查看各标的最近 dt 与 macd_state
  --symbols a,b,c     覆盖默认标的清单
  --limit N           重拉根数（默认 200）
  --selftest          纯本地解析单测（不依赖 O3）
"""
from __future__ import annotations

import argparse
import json
import os
import sys
import urllib.parse
import urllib.request
from datetime import datetime
from typing import Dict, List, Optional

_TDX_WEB = os.environ.get("TDX_WEB_URL", "http://localhost:8080")
_TIMEOUT = float(os.environ.get("MYSTERY_MIN30_TIMEOUT", "15"))
_SCALE = 1000.0
_DEFAULT_LIMIT = int(os.environ.get("MYSTERY_MIN30_BAR_LIMIT", "200"))
_DEADZONE_ABS = float(os.environ.get("MYSTERY_MACD_DEADZONE_ABS", "0.01"))
_DEADZONE_REL = float(os.environ.get("MYSTERY_MACD_DEADZONE_REL", "0.02"))

# store code → (数据源类型, 请求代码)。指数用 index/all（小写前缀），ETF 用 kline-history（6位）。
DEFAULT_TARGETS: Dict[str, tuple] = {
    "000001.SH": ("index", "sh000001"),   # 上证指数
    "399001.SZ": ("index", "sz399001"),   # 深证成指
    "399006.SZ": ("index", "sz399006"),   # 创业板指
    "000300.SH": ("index", "sh000300"),   # 沪深300
    "000016.SH": ("index", "sh000016"),   # 上证50
    "000905.SH": ("index", "sh000905"),   # 中证500
    "000688.SH": ("index", "sh000688"),   # 科创50
    "000852.SH": ("index", "sh000852"),   # 中证1000
    "513130.SH": ("etf",   "513130"),     # 恒生科技ETF（华泰柏瑞，用户自选）
    "159742.SZ": ("etf",   "159742"),     # 恒生科技ETF（系统 hk_index_etfs.json 官方跟踪）
    "159920.SZ": ("etf",   "159920"),     # 恒生ETF（配套）
    # W579_SECTOR: 5只通达信板块(用户关注, 881xxx段)。数据源=通达信 /api/index,
    # store code 用 881xxx.SH(与 scan_results.symbol / to_macd 一致)。
    "881105.SH": ("sector", "sh881105"),  # 农林牧渔
    "881252.SH": ("sector", "sh881252"),  # 医药商业
    "881290.SH": ("sector", "sh881290"),  # 航海装备
    "881314.SH": ("sector", "sh881314"),  # 机器人
    "881459.SH": ("sector", "sh881459"),  # 电力
}

NAMES = {
    "000001.SH": "上证指数", "399001.SZ": "深证成指", "399006.SZ": "创业板指",
    "000300.SH": "沪深300", "000016.SH": "上证50", "000905.SH": "中证500",
    "000688.SH": "科创50", "000852.SH": "中证1000",
    "513130.SH": "恒生科技ETF", "159742.SZ": "恒生科技ETF(官方)",
    "159920.SZ": "恒生ETF",
    "881105.SH": "农林牧渔", "881252.SH": "医药商业", "881290.SH": "航海装备",
    "881314.SH": "机器人", "881459.SH": "电力",
}


def _num(v) -> Optional[float]:
    if v is None:
        return None
    try:
        return round(float(v) / _SCALE, 4)
    except (TypeError, ValueError):
        return None


def fetch_bars(kind: str, req_code: str, limit: int = _DEFAULT_LIMIT) -> List[Dict]:
    """拉分钟K线，归一为 [{dt,open,high,low,close,volume,amount}] 升序。"""
    if kind == "sector":
        # W579_SECTOR: 通达信板块(880/881xxx)分钟K只在 /api/index 有,
        # /api/index/all 对板块恒返回空(实测)。req_code 为 sh+6位(市场号1)。
        url = f"{_TDX_WEB}/api/index"
        params = {"code": req_code, "type": "minute30", "limit": limit}
    elif kind == "index":
        url = f"{_TDX_WEB}/api/index/all"
        params = {"code": req_code, "type": "minute30", "limit": limit}
    else:
        url = f"{_TDX_WEB}/api/kline-history"
        params = {"code": req_code, "type": "minute30", "limit": limit}
    full = url + "?" + urllib.parse.urlencode(params)
    try:
        with urllib.request.urlopen(full, timeout=_TIMEOUT) as r:
            payload = json.loads(r.read().decode("utf-8"))
    except Exception as e:
        raise RuntimeError(f"请求失败 {full}: {str(e)[:120]}")
    if payload.get("code") != 0:
        raise RuntimeError(f"业务错误 {req_code}: {payload.get('message')}")
    data = payload.get("data") or {}
    lst = data.get("List") or data.get("list") or []
    bars = []
    for it in lst:
        raw_dt = str(it.get("Time", ""))
        dt = raw_dt[:16].replace("T", " ")
        if " " not in dt:
            continue
        bars.append({
            "dt": dt, "open": _num(it.get("Open")), "high": _num(it.get("High")),
            "low": _num(it.get("Low")), "close": _num(it.get("Close")),
            "volume": it.get("Volume"), "amount": it.get("Amount"),
        })
    # 按 dt 升序（指数接口可能非严格有序，防御性排序+去重）
    bars.sort(key=lambda b: b["dt"])
    seen, uniq = set(), []
    for b in bars:
        if b["dt"] in seen:
            continue
        seen.add(b["dt"])
        uniq.append(b)
    return uniq


def _aggregate_60min(bars_30: List[Dict]) -> List[Dict]:
    """复用个股聚合口径：按日每2根30m合成1根60m。"""
    from collections import OrderedDict
    by_day: Dict[str, List[Dict]] = OrderedDict()
    for b in bars_30:
        by_day.setdefault(b["dt"][:10], []).append(b)
    out = []
    for _day, day_bars in by_day.items():
        day_bars.sort(key=lambda x: x["dt"])
        for i in range(0, len(day_bars), 2):
            chunk = day_bars[i:i + 2]
            closes = [c["close"] for c in chunk if c.get("close") is not None]
            highs = [c["high"] for c in chunk if c.get("high") is not None]
            lows = [c["low"] for c in chunk if c.get("low") is not None]
            if not closes:
                continue
            out.append({
                "dt": chunk[-1]["dt"], "open": chunk[0].get("open"),
                "high": max(highs) if highs else None,
                "low": min(lows) if lows else None, "close": closes[-1],
                "volume": sum((c.get("volume") or 0) for c in chunk),
                "amount": sum((c.get("amount") or 0) for c in chunk),
            })
    return out


def sync_one(repo, code: str, kind: str, req_code: str, limit: int,
             dry_run: bool) -> Dict:
    bars30 = fetch_bars(kind, req_code, limit)
    if not bars30:
        return {"code": code, "ok": False, "error": "无分钟数据"}
    res: Dict = {"code": code, "name": NAMES.get(code, ""), "kind": kind,
                 "bars30": len(bars30), "latest": bars30[-1]["dt"]}
    if dry_run:
        res["dry_run"] = True
        res["ok"] = True
        return res
    # 复用个股口径：30m 全量覆盖（幂等 INSERT OR REPLACE），60m 本地聚合全量覆盖
    n30 = repo.upsert_bars(code, bars30, "30m")
    bars60 = _aggregate_60min(bars30)
    n60 = repo.upsert_bars(code, bars60, "60m") if bars60 else 0
    # W596：macd_state 唯一写入者为 Rust（minute-macd state-update），
    # 本脚本只负责外部数据源取数与写 K 线，避免双口径漂移。
    res.update({"wrote30": n30, "wrote60": n60, "bars60": len(bars60), "ok": True})
    return res


def _ensure_prod_db() -> None:
    """确保 Min30Repo 写入生产库（未 source .stockrc 时兜底，防止误写默认库）。"""
    if not os.environ.get("MYSTERY_DB_PATH"):
        os.environ["MYSTERY_DB_PATH"] = "/home/ubuntu/stock/data/db/mystery_cache.db"


def _rust_state_update(codes: List[str]) -> Dict:
    """W596：调用 Rust 统一计算并写 macd_state（不发通知、不写冷却）。"""
    if not codes:
        return {"ok": True, "updated": 0}
    import subprocess
    bin_path = os.environ.get("MYSTERY_NATIVE_BIN", "/home/ubuntu/czsc_rust_dev/rust/target/release/mystery-server")
    cmd = [bin_path, "--cli", "minute-macd", "state-update", "--symbols", ",".join(codes)]
    try:
        out = subprocess.run(cmd, capture_output=True, text=True, timeout=120)
        return json.loads(out.stdout.strip().splitlines()[-1]) if out.returncode == 0 and out.stdout.strip() else {"ok": False, "error": out.stderr[-200:]}
    except Exception as e:
        return {"ok": False, "error": str(e)[:160]}


def run(targets: Dict[str, tuple], limit: int, dry_run: bool) -> Dict:
    _ensure_prod_db()
    sys.path.insert(0, "/home/ubuntu/stock/mystery-runtime")
    from mystery.store._repos.min30_repo import Min30Repo
    repo = Min30Repo()
    results = []
    for code, (kind, req_code) in targets.items():
        try:
            results.append(sync_one(repo, code, kind, req_code, limit, dry_run))
        except Exception as e:
            results.append({"code": code, "ok": False, "error": str(e)[:160]})
    state_update = {"ok": True, "updated": 0} if dry_run else _rust_state_update(
        [r["code"] for r in results if r.get("ok")])
    return {"ok": all(r.get("ok") for r in results) and state_update.get("ok", False),
            "synced_at": datetime.now().strftime("%Y-%m-%d %H:%M:%S"),
            "state_update": state_update,
            "results": results}


def status(targets: Dict[str, tuple]) -> Dict:
    _ensure_prod_db()
    sys.path.insert(0, "/home/ubuntu/stock/mystery-runtime")
    from mystery.store._repos.min30_repo import Min30Repo
    repo = Min30Repo()
    out = []
    for code in targets:
        l30 = repo.last_dt(code, "30m")
        l60 = repo.last_dt(code, "60m")
        s30 = repo.get_state(code, "30m")
        s60 = repo.get_state(code, "60m")
        out.append({"code": code, "name": NAMES.get(code, ""),
                    "last30": l30, "last60": l60,
                    "macd30": (s30 or {}).get("state"), "macd60": (s60 or {}).get("state")})
    return {"targets": len(out), "items": out}


def selftest() -> None:
    # 1) 价格缩放
    assert abs(_num(3629100) - 3629.1) < 1e-6, _num(3629100)
    assert abs(_num(438) - 0.438) < 1e-6, _num(438)
    # 2) 60m 聚合（4根30m → 2根60m）
    bars = [
        {"dt": "2026-12-11 10:00", "open": 1, "high": 3, "low": 0.5, "close": 2, "volume": 10, "amount": 100},
        {"dt": "2026-12-11 10:30", "open": 2, "high": 4, "low": 1.5, "close": 3, "volume": 20, "amount": 200},
        {"dt": "2026-12-11 11:00", "open": 3, "high": 5, "low": 2.5, "close": 4, "volume": 30, "amount": 300},
        {"dt": "2026-12-11 11:30", "open": 4, "high": 6, "low": 3.5, "close": 5, "volume": 40, "amount": 400},
    ]
    agg = _aggregate_60min(bars)
    assert len(agg) == 2, agg
    assert agg[0]["open"] == 1 and agg[0]["high"] == 4 and agg[0]["close"] == 3, agg[0]
    assert agg[0]["volume"] == 30 and agg[0]["dt"] == "2026-12-11 10:30", agg[0]
    # 3) 目标清单完整（8指数+3ETF+5板块）
    assert len(DEFAULT_TARGETS) == 16, len(DEFAULT_TARGETS)  # W579_SECTOR: 8指数+3ETF+5板块
    assert DEFAULT_TARGETS["513130.SH"] == ("etf", "513130")
    assert DEFAULT_TARGETS["159742.SZ"] == ("etf", "159742")
    assert DEFAULT_TARGETS["000001.SH"] == ("index", "sh000001")
    assert DEFAULT_TARGETS["881105.SH"] == ("sector", "sh881105")
    # 4) 生产库兜底
    old = os.environ.pop("MYSTERY_DB_PATH", None)
    _ensure_prod_db()
    assert os.environ["MYSTERY_DB_PATH"] == "/home/ubuntu/stock/data/db/mystery_cache.db"
    if old is None:
        os.environ.pop("MYSTERY_DB_PATH", None)
    else:
        os.environ["MYSTERY_DB_PATH"] = old
    print("SELFTEST OK: 缩放 + 60m聚合 + 目标清单(含5板块) + 生产库兜底")


def main() -> int:
    ap = argparse.ArgumentParser()
    ap.add_argument("--dry-run", action="store_true")
    ap.add_argument("--status", action="store_true")
    ap.add_argument("--selftest", action="store_true")
    ap.add_argument("--limit", type=int, default=_DEFAULT_LIMIT)
    ap.add_argument("--symbols", default=None, help="逗号分隔 store code，覆盖默认清单")
    args = ap.parse_args()

    if args.selftest:
        selftest()
        return 0

    targets = DEFAULT_TARGETS
    if args.symbols:
        codes = [c.strip() for c in args.symbols.split(",") if c.strip()]
        unknown = [c for c in codes if c not in DEFAULT_TARGETS]
        if unknown:
            print(json.dumps({"ok": False, "error": f"未知代码: {unknown}"}, ensure_ascii=False))
            return 2
        targets = {c: DEFAULT_TARGETS[c] for c in codes}

    try:
        result = status(targets) if args.status else run(targets, args.limit, args.dry_run)
        print(json.dumps(result, ensure_ascii=False, default=str))
        return 0 if result.get("ok", True) else 1
    except Exception as e:
        print(json.dumps({"ok": False, "error": str(e)[:300]}, ensure_ascii=False))
        return 1


if __name__ == "__main__":
    sys.exit(main())

#!/usr/bin/env python3
"""W503 金标：调用生产 analyze_live_panel.py 现算完整 payload（含 accumulation）。"""
import json, sys, os
from pathlib import Path

REPO = Path("/home/ubuntu/stock/czsc_mi")
sys.path.insert(0, str(REPO))
os.environ.setdefault("MYSTERY_REPO_DIR", str(REPO))

# 加载生产服务完整环境（与 Rust 诊断 CLI 同源），确保 market.db 指向真实主库
_env_file = "/tmp/w501_mystery_env.txt"
if os.path.exists(_env_file):
    with open(_env_file, "rb") as _f:
        for _raw in _f.read().split(b"\0"):
            if not _raw or b"=" not in _raw:
                continue
            _k, _v = _raw.split(b"=", 1)
            os.environ[_k.decode()] = _v.decode()

SYMBOLS = ["600312.SH", "300436.SZ", "600519.SH", "000690.SZ", "920839.BJ"]

# 直接复用生产桥接脚本的 cmd_analyze 口径
sys.path.insert(0, str(REPO / "scripts"))
import importlib.util
spec = importlib.util.spec_from_file_location("analyze_live_panel", Path("/home/ubuntu/czsc_rust_dev/rust/scripts/analyze_live_panel.py"))
mod = importlib.util.module_from_spec(spec)
spec.loader.exec_module(mod)

out = {}
for sym in SYMBOLS:
    # 捕获 stdout JSON（cmd_analyze print）
    import io
    from contextlib import redirect_stdout
    buf = io.StringIO()
    with redirect_stdout(buf):
        mod.cmd_analyze(sym, True)
    raw = buf.getvalue().strip()
    try:
        d = json.loads(raw)
    except Exception as e:
        print(f"[WARN] {sym} json parse fail: {e}, raw={raw[:200]}")
        continue
    if not d.get("ok"):
        print(f"[WARN] {sym} ok=false: {d.get('error')}")
        continue
    payload = d.get("payload") or {}
    out[sym] = payload
    print(f"{sym}: keys={len(payload)} score={payload.get('score')} has_acc={'accumulation' in payload} "
          f"has_chan={'chan' in payload} has_candlestick={'candlestick' in payload}")

path = "/home/ubuntu/w503_analyze_live_gold.json"
with open(path, "w", encoding="utf-8") as f:
    json.dump(out, f, ensure_ascii=False, default=str)
print(f"\n金标已写: {path}  symbols={len(out)}")

#!/usr/bin/env python3
"""W503 对拍：Rust 原生现算 payload vs Python analyze_live 金标，逐字段递归 diff。"""
import json, subprocess, sys, os

RUST_BIN = "/home/ubuntu/czsc_rust_dev/rust/target/debug/mystery-server"
GOLD = "/home/ubuntu/w503_analyze_live_gold.json"
TOL = 1e-6

gold = json.load(open(GOLD, encoding="utf-8"))

def load_env():
    env = dict(os.environ)
    p = "/tmp/w501_mystery_env.txt"
    if os.path.exists(p):
        with open(p, "rb") as f:
            for raw in f.read().split(b"\0"):
                if not raw or b"=" not in raw:
                    continue
                k, v = raw.split(b"=", 1)
                env[k.decode()] = v.decode()
    return env

def norm(v):
    """归一化：bool/数字/字符串/None，便于比较。"""
    if isinstance(v, bool):
        return ("bool", v)
    if isinstance(v, (int, float)):
        return ("num", round(float(v), 6))
    if isinstance(v, str):
        return ("str", v.strip())
    if v is None:
        return ("none",)
    return None

def deep_diff(a, b, path="", diffs=None):
    if diffs is None:
        diffs = []
    na, nb = norm(a), norm(b)
    if na is not None or nb is not None:
        if na != nb:
            diffs.append((path, a, b))
        return diffs
    if isinstance(a, dict) and isinstance(b, dict):
        for k in sorted(set(a) | set(b)):
            if k not in a:
                diffs.append((path + "." + k, "<MISSING>", b[k]))
            elif k not in b:
                diffs.append((path + "." + k, a[k], "<MISSING>"))
            else:
                deep_diff(a[k], b[k], path + "." + k, diffs)
    elif isinstance(a, list) and isinstance(b, list):
        if len(a) != len(b):
            diffs.append((path + ".len", len(a), len(b)))
        for i, (x, y) in enumerate(zip(a, b)):
            deep_diff(x, y, f"{path}[{i}]", diffs)
    else:
        if type(a) != type(b) or a != b:
            diffs.append((path, a, b))
    return diffs

env = load_env()
all_diffs = {}
for sym, exp in gold.items():
    r = subprocess.run([RUST_BIN, "--analyze-live-native", sym],
                       capture_output=True, env=env, text=True, timeout=60)
    if r.returncode != 0:
        print(f"[ERROR] {sym} rust exit={r.returncode}: {r.stderr[:200]}")
        all_diffs[sym] = [("RUST_ERROR", r.stderr[:200], "")]
        continue
    try:
        got = json.loads(r.stdout)
    except Exception as e:
        print(f"[ERROR] {sym} rust json: {e}, raw={r.stdout[:200]}")
        all_diffs[sym] = [("RUST_JSON", r.stdout[:200], "")]
        continue
    # deep_diff(a=exp[Python金标], b=got[Rust]) → 打印时 R=Rust, P=Python
    diffs = deep_diff(exp, got)
    all_diffs[sym] = diffs
    print(f"{sym}: top_keys rust={len(got)} exp={len(exp)} diffs={len(diffs)}")
    for p, a, b in diffs[:12]:
        print(f"   {p}: R={str(b)[:80]} | P={str(a)[:80]}")

total = sum(len(v) for v in all_diffs.values())
print(f"\n=== 总差异数: {total} ===")
json.dump({k: [list(x) for x in v] for k, v in all_diffs.items()},
          open("/home/ubuntu/w503_diff.json", "w", encoding="utf-8"), ensure_ascii=False, default=str)
sys.exit(0 if total == 0 else 1)

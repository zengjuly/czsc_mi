#!/usr/bin/env python3
# -*- coding: utf-8 -*-
"""W536：同步个股→通达信经典56行业归属映射到 tdx_industry_member。

数据源：injoyai/tdx 网络协议（Go 探针 /tmp/probe_hy 直连通达信主站 7709）
  - /tmp/tdx_hy.json  全市场个股 T 码归属（GetTdxHy，5671 只）
  - /tmp/tdx_zs.json  板块名↔指数代码↔Ref(T码)映射（GetTdxZs，604 条）
  - 探针源码：czsc_rust_dev/docs/probe_hy.go（可重建），二进制 /tmp/probe_hy
权威清单：同目录 tdx_classic_56.json（56 个经典二级行业，8803xx~8804xx）
匹配规则：个股 T 码按最长前缀匹配行业 Ref（如 T060501→旅游 优先于 T0605→酒店餐饮），
  取前5位(T+一级2位+二级2位)归入 56 行业；未匹配/空码跳过。
落库：tdx_industry_member(sector_code=tdx_880xxx, stock_code=sh.600000, ...)
外部数据源服务保持 Python/Go；本脚本为灌数入口，可重复执行（全量重建幂等）。

用法：
  python sync_tdx_industry_member.py            # 用现有 JSON（若当日新鲜）
  python sync_tdx_industry_member.py --refresh  # 强制重新跑 Go 探针取数
"""
import collections
import datetime
import json
import os
import sqlite3
import subprocess
import sys

HERE = os.path.dirname(os.path.abspath(__file__))
DB = os.environ.get("MYSTERY_DB_PATH", "/home/ubuntu/stock/data/db/mystery_cache.db")
MANIFEST = os.path.join(HERE, "tdx_classic_56.json")
HY_JSON = "/tmp/tdx_hy.json"
ZS_JSON = "/tmp/tdx_zs.json"
PROBE_BIN = "/tmp/probe_hy"
PROBE_SRC = os.path.join(HERE, "probe_hy.go")
TDX_ROOT = "/tmp/tdx_probe/tdx-master"


def refresh_probe():
    """重新编译（如需）并运行 Go 探针，刷新 hy/zs JSON。"""
    if not os.path.exists(TDX_ROOT):
        raise RuntimeError("缺少 %s，请先下载 injoyai/tdx 库" % TDX_ROOT)
    cmd = [PROBE_BIN]
    if not os.path.exists(PROBE_BIN):
        # 源码在独立 cmd 目录编译（避免与 package tdx 冲突）
        dst = os.path.join(TDX_ROOT, "cmd", "probe_hy", "main.go")
        os.makedirs(os.path.dirname(dst), exist_ok=True)
        with open(PROBE_SRC, encoding="utf-8") as f:
            content = f.read()
        with open(dst, "w", encoding="utf-8") as f:
            f.write(content)
        env = dict(os.environ)
        env["PATH"] = "/usr/local/go/bin:" + env.get("PATH", "")
        env["GOTOOLCHAIN"] = "auto"
        subprocess.run(["go", "build", "-o", PROBE_BIN, "."], cwd=os.path.dirname(dst), env=env, check=True)
    print("运行 Go 探针取通达信行业归属...")
    subprocess.run(cmd, check=True, timeout=180)


def market_prefix(market, code):
    """TdxHy.Market: 0=深 1=沪 → 内部码 sz./sh. + 6位代码。"""
    return ("sh." if market == 1 else "sz.") + code


def main():
    refresh = "--refresh" in sys.argv
    # 数据新鲜度：默认当日且文件存在才复用，否则重取
    today = datetime.date.today().isoformat()
    fresh = (os.path.exists(HY_JSON) and os.path.exists(ZS_JSON)
             and datetime.date.fromtimestamp(os.path.getmtime(HY_JSON)).isoformat() == today)
    if refresh or not fresh:
        refresh_probe()

    hy = json.load(open(HY_JSON, encoding="utf-8"))
    zs = json.load(open(ZS_JSON, encoding="utf-8"))
    inds = json.load(open(MANIFEST, encoding="utf-8"))["industries"]
    code2name = {i["code"]: i["name"] for i in inds}

    # 建立 Ref→行业 映射（最长前缀优先排序）
    refs = []
    for r in zs:
        if r.get("code") in code2name and r.get("ref"):
            refs.append((r["ref"], r["code"], code2name[r["code"]]))
    refs.sort(key=lambda x: -len(x[0]))
    if len({r[1] for r in refs}) != len(inds):
        print("警告：部分行业在 zs 中无 Ref，将无成分", file=sys.stderr)

    # 匹配
    members = collections.defaultdict(list)  # sector_code -> [(stock_code,name,tdx_hy)]
    stats = collections.Counter()
    no_match = 0
    for r in hy:
        t = r.get("tdx_hy") or ""
        if not t:
            continue
        hit = None
        for ref, code, name in refs:
            if t.startswith(ref):
                hit = (code, name)
                break
        if not hit:
            no_match += 1
            continue
        scode = "tdx_" + hit[0]
        members[scode].append((market_prefix(r["market"], r["code"]), t))
        stats[hit[1]] += 1

    conn = sqlite3.connect(DB)
    now = datetime.datetime.now().isoformat(timespec="seconds")
    conn.execute("""CREATE TABLE IF NOT EXISTS tdx_industry_member (
        sector_code TEXT NOT NULL,
        stock_code  TEXT NOT NULL,
        tdx_hy_code TEXT,
        source_type TEXT NOT NULL DEFAULT 'injoyai_tdx',
        update_time TEXT,
        PRIMARY KEY (sector_code, stock_code)
    )""")
    conn.execute("CREATE INDEX IF NOT EXISTS idx_tim_stock ON tdx_industry_member(stock_code)")
    old = conn.execute("SELECT COUNT(*) FROM tdx_industry_member").fetchone()[0]
    conn.execute("DELETE FROM tdx_industry_member")
    total = 0
    for scode, lst in members.items():
        for stock_code, tcode in lst:
            conn.execute(
                "INSERT INTO tdx_industry_member(sector_code,stock_code,tdx_hy_code,source_type,update_time) "
                "VALUES(?,?,?,?,?)",
                (scode, stock_code, tcode, "injoyai_tdx", now))
            total += 1
    conn.commit()
    conn.close()

    print("=== 汇总 ===")
    print("清理旧数据 %d 行，写入 %d 行，覆盖 %d 个行业" % (old, total, len(members)))
    print("未匹配个股 %d（空码或非56行业T码）" % no_match)
    print("行业成分数 min=%d max=%d" % (min(stats.values()), max(stats.values())))
    for name in ["农林牧渔", "煤炭", "半导体", "银行", "软件服务", "旅游", "酒店餐饮"]:
        print("  %-6s %d" % (name, stats[name]))
    zero = [i["name"] for i in inds if stats[i["name"]] == 0]
    print("零成分行业", zero if zero else "无")
    if zero:
        sys.exit(1)


if __name__ == "__main__":
    main()

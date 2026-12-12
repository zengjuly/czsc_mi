#!/usr/bin/env python3
# -*- coding: utf-8 -*-
"""W566-2: 通达信「投资日记 / 云笔记」本地数据 → czsc_mi「个股评论」通用加载框架。

需求（用户 2026-12-12）：
  * 另根据通达信的「投资日记」的「云笔记」的本地数据加载到「个股评论」中。

现状：O3 与 mi_fav 仓库均无该数据（通达信投资日志默认在用户本地 Windows
  T0002\\diary 目录，或用户从客户端导出的 CSV/TXT/Excel）。数据源路径由用户后续提供，
  本模块先把「解析 + 去重 + 写入 + 定时 + 状态」框架落地，路径留可配置，未配置时安全跳过。

支持的数据形态（自动识别）：
  1) 结构化文本：CSV / TSV（列名含 code/symbol/日期/内容/content 等）
  2) 纯文本日记：每行含 6 位股票代码 + 文本（按行切条）
  3) JSON：数组或 {items:[...]}，元素含 symbol/code + content/text
  4) Excel：.xlsx / .xls（首个 sheet，列名启发式）
  5) 通达信二进制 diary：TdxDiary_Idx 索引（104B/条）
       struct: int id; char dummy1; char symbol[7]; int date; int time;
               int weather; char title[64]; int offset; int length;
               int date2; int time2;   （对齐后 104 字节）
       配套 <symbol>.cnt 存正文（按 offset/length 取）。

写入链路：复用 Web API POST /api/comment/add（Bearer token），与前端手动评论同源，
  保留 backup + base64 编码，避免直写 SQLite 绕过 backup 机制。

去重：以 (symbol, 规范化 content 的 sha256) 为键，读取现有 stock_comment 全量比对，
  已存在的跳过，只新增缺失条目 → 可反复运行不重复写。

CLI:
  python3 sync_tdx_diary.py                    # 加载（未配置源目录则安全跳过）
  python3 sync_tdx_diary.py --dry-run          # 只解析+去重预览，不写库
  python3 sync_tdx_diary.py --file <path>      # 指定单个文件（覆盖扫描）
  python3 sync_tdx_diary.py --status           # 打印最近加载状态
  python3 sync_tdx_diary.py --selftest         # 用合成 fixture 跑解析/去重单测
"""
from __future__ import annotations

import argparse
import base64
import csv
import fcntl
import hashlib
import hmac
import json
import os
import re
import struct
import sys
import time
from datetime import datetime
from pathlib import Path
from typing import List, Dict, Optional

# ── 可配置环境变量 ─────────────────────────────────────────────────────────
TDX_DIARY_DIR = os.environ.get("TDX_DIARY_DIR", "")            # 源目录（留空=跳过）
API_BASE = os.environ.get("MYSTERY_API_BASE", "http://127.0.0.1:18620")
WEB_AUTH = os.environ.get("MYSTERY_WEB_AUTH", "/home/ubuntu/.config/czsc_mi/web_auth.json")
STATE_FILE = Path(os.environ.get("TDX_DIARY_STATE", "/home/ubuntu/stock/data/tdx_diary_sync.json"))
LOCK_FILE = STATE_FILE.parent / ".tdx_diary.lock"
BATCH_SLEEP = float(os.environ.get("TDX_DIARY_BATCH_SLEEP", "0"))  # 每条写入间隔，默认 0

CODE_RE = re.compile(r"(?<!\d)([036]\d{5}|[48]\d{5})(?!\d)")  # A股 6 位代码
EXCH = lambda c: "SH" if c[0] in "69" else ("BJ" if c[0] in "48" else "SZ")


def _now() -> str:
    return datetime.now().strftime("%Y-%m-%d %H:%M:%S")


def _norm(s: str) -> str:
    return re.sub(r"\s+", "", s or "")


def _hash(s: str) -> str:
    return hashlib.sha256(_norm(s).encode("utf-8")).hexdigest()[:16]


def std_symbol(code: str) -> str:
    c = re.sub(r"\D", "", code)[-6:]
    return f"{c}.{EXCH(c)}" if len(c) == 6 else ""


# ── token（对齐 Rust auth.rs / Python make_auth_token） ─────────────────────
def make_token() -> str:
    try:
        c = json.loads(Path(WEB_AUTH).read_text(encoding="utf-8"))
    except Exception:
        return ""
    key = hashlib.sha256(("czsc_mi_auth_token:" + c["hash"]).encode()).digest()
    exp = int(time.time()) + 48 * 3600
    nonce = format(int(time.time()), "x") + format(os.getpid(), "x")
    payload = f"{exp}.{nonce}"
    sig = hmac.new(key, (payload + "|" + c["user"]).encode(), hashlib.sha256).hexdigest()[:32]
    return f"{payload}.{sig}"


# ── 解析：结构化文本 / JSON / Excel ────────────────────────────────────────
def _pick(row: dict, keys: List[str]) -> str:
    low = {str(k).strip().lower(): v for k, v in row.items()}
    for k in keys:
        if k in low and low[k] not in (None, ""):
            return str(low[k])
    return ""


def parse_rows(rows: List[dict]) -> List[Dict]:
    """从 dict 行列表抽取 {symbol, content, date, title}。"""
    out: List[Dict] = []
    for row in rows:
        code = _pick(row, ["symbol", "code", "股票代码", "代码", "证券代码"])
        content = _pick(row, ["content", "text", "note", "内容", "日记", "笔记", "正文", "comment"])
        date = _pick(row, ["date", "datetime", "time", "日期", "时间", "created_at"])
        title = _pick(row, ["title", "标题", "subject"])
        if not code and not content:
            continue
        sym = std_symbol(code) if code else ""
        # 若代码为空，尝试从内容里找股票代码
        if not sym:
            m = CODE_RE.search(content)
            if m:
                sym = std_symbol(m.group(1))
        if not sym or not content:
            continue
        text = (f"[{date}] " if date else "") + (f"{title}：" if title else "") + content
        out.append({"symbol": sym, "content": text.strip(), "date": date, "title": title})
    return out


def parse_csv(path: Path) -> List[Dict]:
    raw = path.read_bytes()
    text = None
    for enc in ("utf-8-sig", "gbk", "utf-8", "latin-1"):
        try:
            text = raw.decode(enc)
            break
        except UnicodeDecodeError:
            continue
    if text is None:
        return []
    sample = text[:4096]
    try:
        delim = csv.Sniffer().sniff(sample).delimiter
    except Exception:
        delim = "\t" if "\t" in sample else ","
    reader = csv.DictReader(text.splitlines(), delimiter=delim)
    return parse_rows([dict(r) for r in reader])


def parse_txt(path: Path) -> List[Dict]:
    raw = path.read_bytes()
    text = None
    for enc in ("utf-8-sig", "gbk", "utf-8", "latin-1"):
        try:
            text = raw.decode(enc)
            break
        except UnicodeDecodeError:
            continue
    if text is None:
        return []
    out: List[Dict] = []
    block: List[str] = []
    cur_sym = ""

    def flush():
        nonlocal block, cur_sym
        if cur_sym and block:
            content = "\n".join(block).strip()
            if content:
                out.append({"symbol": cur_sym, "content": content, "date": "", "title": ""})
        block = []

    for line in text.splitlines():
        m = CODE_RE.search(line)
        if m:
            flush()
            cur_sym = std_symbol(m.group(1))
            # 去掉代码后的首段也作为内容
            rest = CODE_RE.sub("", line, count=1).strip(" ：:,-—")
            if rest:
                block.append(rest)
        elif cur_sym and line.strip():
            block.append(line.rstrip())
    flush()
    return out


def parse_json(path: Path) -> List[Dict]:
    try:
        d = json.loads(path.read_text(encoding="utf-8"))
    except Exception:
        return []
    if isinstance(d, dict):
        d = d.get("items") or d.get("data") or d.get("comments") or []
    if not isinstance(d, list):
        return []
    rows = [x for x in d if isinstance(x, dict)]
    return parse_rows(rows)


def parse_xlsx(path: Path) -> List[Dict]:
    try:
        import openpyxl
    except ImportError:
        return []
    try:
        wb = openpyxl.load_workbook(path, read_only=True, data_only=True)
        ws = wb.active
        it = ws.iter_rows(values_only=True)
        header = [str(x).strip() if x is not None else "" for x in next(it, ())]
        rows = [dict(zip(header, r)) for r in it if any(c is not None for c in r)]
        return parse_rows(rows)
    except Exception:
        return []


# ── 解析：通达信二进制 diary ───────────────────────────────────────────────
# TdxDiary_Idx（C struct，4 字节对齐，共 104 字节）
# <i id(4) <c dummy(1) 7s symbol  <i date <i time <i weather 64s title <i offset <i length <i date2 <i time2
IDX_FMT = "<i c 7s i i i 64s i i i i"
IDX_SIZE = struct.calcsize(IDX_FMT)


def _gbk(b: bytes) -> str:
    for enc in ("gbk", "utf-8", "latin-1"):
        try:
            return b.decode(enc)
        except UnicodeDecodeError:
            continue
    return ""


def parse_binary_diary(path: Path) -> List[Dict]:
    """解析单个二进制索引文件；正文按 offset/length 在同目录 <symbol前6位>.cnt 读取。"""
    raw = path.read_bytes()
    if len(raw) < IDX_SIZE:
        return []
    out: List[Dict] = []
    cnt_cache: Dict[str, bytes] = {}
    for off in range(0, len(raw) - IDX_SIZE + 1, IDX_SIZE):
        rec = raw[off:off + IDX_SIZE]
        try:
            (rid, _dummy, symbol_b, date, _tm, _weather, title_b,
             c_off, c_len, _date2, _time2) = struct.unpack(IDX_FMT, rec)
        except struct.error:
            continue
        if rid == 0xFFFFFFFF:  # deleted
            continue
        sym6 = _gbk(symbol_b).strip("\x00 ")
        sym = std_symbol(sym6)
        if not sym or c_len <= 0:
            continue
        cnt_name = sym6 + ".cnt"
        cnt_path = path.parent / cnt_name
        if cnt_name not in cnt_cache:
            cnt_cache[cnt_name] = cnt_path.read_bytes() if cnt_path.is_file() else b""
        body = cnt_cache[cnt_name][c_off:c_off + c_len]
        content = _gbk(body).strip("\x00 ")
        if not content:
            continue
        title = _gbk(title_b).strip("\x00 ")
        ds = f"{date // 10000:04d}-{date // 100 % 100:02d}-{date % 100:02d}" if date > 10000000 else ""
        text = (f"[{ds}] " if ds else "") + (f"{title}：" if title else "") + content
        out.append({"symbol": sym, "content": text.strip(), "date": ds, "title": title})
    return out


# ── 文件分派 ───────────────────────────────────────────────────────────────
def parse_file(path: Path) -> List[Dict]:
    ext = path.suffix.lower()
    if ext in (".csv", ".tsv", ".txt"):
        parsed = parse_csv(path) if ext in (".csv", ".tsv") else []
        return parsed or parse_txt(path)
    if ext == ".json":
        return parse_json(path)
    if ext in (".xlsx", ".xls"):
        return parse_xlsx(path)
    if ext in (".dat", ".idx", ".cnt"):
        return parse_binary_diary(path)
    return []


def collect(src: Path, single_file: Optional[str]) -> List[Dict]:
    if single_file:
        paths = [Path(single_file)]
    else:
        if not src or not src.is_dir():
            return []
        paths = [p for p in src.rglob("*")
                 if p.is_file() and p.suffix.lower() in
                 {".csv", ".tsv", ".txt", ".json", ".xlsx", ".xls", ".dat", ".idx"}]
    out: List[Dict] = []
    for p in paths:
        try:
            out.extend(parse_file(p))
        except Exception:
            continue
    return out


# ── 去重 + 写入 ────────────────────────────────────────────────────────────
def _maybe_b64decode(s: str) -> str:
    """list API 返回的 content 是 DB 中的 base64 文本，解码还原为明文用于去重比对。"""
    if not s:
        return s
    try:
        raw = base64.b64decode(s, validate=True)
        return raw.decode("utf-8")
    except Exception:
        return s  # 非 base64（历史明文数据）直接用


def existing_for_symbol(symbol: str, token: str) -> set:
    """读取某只股票现有评论，返回 content_hash 集合，保证幂等。"""
    import urllib.parse, urllib.request
    if not token:
        return set()
    url = f"{API_BASE}/api/comment/list?symbol={urllib.parse.quote(symbol)}"
    req = urllib.request.Request(url, headers={"Authorization": f"Bearer {token}"})
    try:
        with urllib.request.urlopen(req, timeout=10) as r:
            d = json.loads(r.read().decode("utf-8"))
        return {_hash(_maybe_b64decode(x.get("content", ""))) for x in d.get("data", [])}
    except Exception:
        return set()


def write_comment(symbol: str, content: str, token: str) -> bool:
    # 注意：handler comment_add_handler 内部会做 comment_b64()，
    # 因此这里必须发明文，不能自己 base64（否则双重编码）。
    import urllib.request
    body = json.dumps({"symbol": symbol, "content": content}).encode()
    req = urllib.request.Request(
        f"{API_BASE}/api/comment/add", data=body, method="POST",
        headers={"Content-Type": "application/json", "Authorization": f"Bearer {token}"})
    try:
        with urllib.request.urlopen(req, timeout=15) as r:
            return json.loads(r.read().decode("utf-8")).get("ok", False)
    except Exception:
        return False


# ── 主流程 ─────────────────────────────────────────────────────────────────
def run(single_file: Optional[str], dry_run: bool) -> dict:
    src = Path(TDX_DIARY_DIR) if TDX_DIARY_DIR else None
    if not single_file and (not src or not src.exists()):
        st = {"ok": True, "skipped": True, "reason": "未配置 TDX_DIARY_DIR 或目录不存在",
              "synced_at": _now()}
        _write_state(st)
        return st

    entries = collect(src, single_file)
    # dry-run 也生成 token（只读现有评论做去重预览），写操作仍由 dry_run 拦住
    token = make_token()
    added, skipped, by_symbol = 0, 0, {}
    seen: Dict[str, set] = {}
    for e in entries:
        sym, h = e["symbol"], _hash(e["content"])
        if sym not in seen:
            seen[sym] = existing_for_symbol(sym, token) if token else set()
        if h in seen[sym]:
            skipped += 1
            continue
        if not dry_run:
            if write_comment(sym, e["content"], token):
                seen[sym].add(h)
                added += 1
                if BATCH_SLEEP > 0:
                    time.sleep(BATCH_SLEEP)
        else:
            added += 1
        by_symbol[sym] = by_symbol.get(sym, 0) + 1

    st = {"ok": True, "skipped": False, "dry_run": dry_run, "synced_at": _now(),
          "source": single_file or str(src), "parsed": len(entries),
          "added": added, "dup_skipped": skipped, "symbols": len(by_symbol)}
    if not dry_run:
        _write_state(st)
    return st


def _write_state(st: dict) -> None:
    STATE_FILE.parent.mkdir(parents=True, exist_ok=True)
    STATE_FILE.write_text(json.dumps(st, ensure_ascii=False, indent=2), encoding="utf-8")


def selftest() -> int:
    """合成 fixture：CSV + TXT + JSON + 二进制 diary，验证解析与去重键。"""
    import tempfile
    tmp = Path(tempfile.mkdtemp(prefix="w566_diary_"))
    # CSV
    (tmp / "d.csv").write_text(
        "代码,日期,内容\n600519,2026-12-01,贵州茅台 观察年线突破\n000001.SZ,2026-12-02,平安银行 等待金叉\n",
        encoding="utf-8")
    csv_rows = parse_csv(tmp / "d.csv")
    assert len(csv_rows) == 2, csv_rows
    assert csv_rows[0]["symbol"] == "600519.SH", csv_rows[0]
    assert csv_rows[1]["symbol"] == "000001.SZ", csv_rows[1]
    # TXT
    (tmp / "d.txt").write_text(
        "2026-12-03 002157 年线走平，等待5日线金叉\n继续观察量能\n", encoding="utf-8")
    txt_rows = parse_txt(tmp / "d.txt")
    assert txt_rows and txt_rows[0]["symbol"] == "002157.SZ", txt_rows
    # JSON
    (tmp / "d.json").write_text(
        json.dumps([{"code": "300824", "content": "顺上突破", "date": "2026-12-04"}]),
        encoding="utf-8")
    js = parse_json(tmp / "d.json")
    assert js and js[0]["symbol"] == "300824.SZ", js
    # 二进制 diary：构造 1 条索引 + .cnt 正文
    sym6 = "600036"
    title = "招商银行".encode("gbk").ljust(64, b"\x00")
    content = "银行板块企稳，关注MLF".encode("gbk")
    (tmp / (sym6 + ".cnt")).write_bytes(content)
    rec = struct.pack(IDX_FMT, 1, b"\x00", sym6.encode("ascii").ljust(7, b"\x00"),
                      20261205, 93000, 0, title, 0, len(content), 20261205, 93000)
    assert len(rec) == IDX_SIZE, (len(rec), IDX_SIZE)
    (tmp / "diary.idx").write_bytes(rec)
    bin_rows = parse_binary_diary(tmp / "diary.idx")
    assert bin_rows and bin_rows[0]["symbol"] == "600036.SH", bin_rows
    assert "招商银行" in bin_rows[0]["content"], bin_rows
    # 去重键稳定
    assert _hash("  年线 走平 ") == _hash("年线走平")
    print(json.dumps({"ok": True, "selftest": "PASS", "idx_size": IDX_SIZE,
                      "csv": len(csv_rows), "txt": len(txt_rows),
                      "json": len(js), "binary": len(bin_rows)}, ensure_ascii=False))
    return 0


def main() -> int:
    ap = argparse.ArgumentParser()
    ap.add_argument("--file", help="指定单个文件")
    ap.add_argument("--dry-run", action="store_true")
    ap.add_argument("--status", action="store_true")
    ap.add_argument("--selftest", action="store_true")
    args = ap.parse_args()

    if args.selftest:
        return selftest()
    if args.status:
        try:
            print(json.dumps(json.loads(STATE_FILE.read_text(encoding="utf-8")),
                             ensure_ascii=False, indent=2))
        except Exception:
            print("{}")
        return 0

    STATE_FILE.parent.mkdir(parents=True, exist_ok=True)
    with open(LOCK_FILE, "w") as lf:
        try:
            fcntl.flock(lf, fcntl.LOCK_EX | fcntl.LOCK_NB)
        except BlockingIOError:
            print(json.dumps({"ok": False, "error": "另一个 diary 同步正在运行"}, ensure_ascii=False))
            return 0
        try:
            result = run(args.file, args.dry_run)
            print(json.dumps(result, ensure_ascii=False))
            return 0 if result.get("ok") else 1
        except Exception as e:  # noqa: BLE001
            err = {"ok": False, "error": str(e)[:400], "synced_at": _now()}
            _write_state(err)
            print(json.dumps(err, ensure_ascii=False), file=sys.stderr)
            return 1


if __name__ == "__main__":
    sys.exit(main())

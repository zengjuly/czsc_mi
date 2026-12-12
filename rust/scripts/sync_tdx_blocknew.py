#!/usr/bin/env python3
# -*- coding: utf-8 -*-
"""W566: 从 mi_fav 远端 tdx/T0002/blocknew 同步「通达信本地板块数据」到本地。

需求（用户 2026-12-12）：
  * O3 czsc_mi 增加 tdx 本地板块数据的同步，从 https://github.com/zengjuly/mi_fav/tree/main/tdx/T0002/blocknew 获取
  * 定时 30 分钟一次自动更新，以远端为准
  * 自选股页面的「通达信板块同步」即从此目录加载数据

设计（外部数据源脚本，保持 Python，不切 Rust；对齐 sync_industry_kline.py 的定位）：
  * 用本地 mi_fav clone（/home/ubuntu/mi_fav，凭 .mi_fav_token 鉴权）作中转：
    git fetch origin main → git archive origin/main tdx/T0002/blocknew → 解到本地目录。
  * 「以远端为准」：目标目录整体替换（tmp + rename），远端没有的本地 .blk 会被删除。
  * 落盘目录 TDX_BLOCKNEW_DIR（默认 /home/ubuntu/stock/data/tdx_blocknew），
    与 Rust native_tdx::resolve_blocknew_dirs() 读取的环境变量同名，同步完即被自选股
    「通达信板块同步」读取（sync_boards → resolve_blocknew_dirs → TDX_BLOCKNEW_DIR）。
  * 写一份同步状态 json（synced_at / commit / file_count），供前端与排障查看。
  * 原子替换 + flock 防并发；失败不破坏上一次成功的目录。

CLI:
  python3 sync_tdx_blocknew.py            # 同步（默认）
  python3 sync_tdx_blocknew.py --status   # 仅打印当前同步状态
  python3 sync_tdx_blocknew.py --dry-run  # 只 fetch + 统计，不落盘
"""
from __future__ import annotations

import argparse
import fcntl
import json
import os
import shutil
import subprocess
import sys
import time
from datetime import datetime
from pathlib import Path

MI_FAV_REPO = os.environ.get("MI_FAV_REPO_DIR", "/home/ubuntu/mi_fav")
REMOTE = os.environ.get("MI_FAV_REMOTE", "origin")
BRANCH = os.environ.get("MI_FAV_BRANCH", "main")
SUBPATH = "tdx/T0002/blocknew"
DEST = Path(os.environ.get("TDX_BLOCKNEW_DIR", "/home/ubuntu/stock/data/tdx_blocknew"))
STATE_FILE = DEST.parent / "tdx_blocknew_sync.json"
LOCK_FILE = DEST.parent / ".tdx_blocknew.lock"


def _now() -> str:
    return datetime.now().strftime("%Y-%m-%d %H:%M:%S")


def _git(args, timeout=120):
    r = subprocess.run(["git", "-C", MI_FAV_REPO] + args,
                       capture_output=True, text=True, timeout=timeout)
    return r.returncode, (r.stdout + r.stderr).strip()


def _read_state() -> dict:
    try:
        return json.loads(STATE_FILE.read_text(encoding="utf-8"))
    except Exception:
        return {}


def _write_state(state: dict) -> None:
    STATE_FILE.parent.mkdir(parents=True, exist_ok=True)
    STATE_FILE.write_text(json.dumps(state, ensure_ascii=False, indent=2), encoding="utf-8")


def _fetch() -> str:
    """fetch 远端，返回远端 commit 短 hash。失败抛错。"""
    rc, out = _git(["fetch", "--quiet", REMOTE, BRANCH])
    if rc != 0:
        raise RuntimeError(f"git fetch 失败: {out[:300]}")
    rc, sha = _git(["rev-parse", "--short", f"{REMOTE}/{BRANCH}"])
    if rc != 0:
        raise RuntimeError(f"git rev-parse 失败: {sha[:300]}")
    return sha.strip()


def _archive_count(ref: str):
    """统计远端 blocknew 下的 .blk 数量（不落盘）。

    注意：git ls-tree 默认会把中文文件名 quote 成 \"...\\351...\"，
    直接 grep '\\.blk$' 会漏计。必须用 -z (NUL 分隔) 保证中文名原样输出。
    同时区分根目录（Rust list_blk_files 只读第一层）与子目录 LastSync。
    """
    rc, out = _git(["ls-tree", "-r", "-z", "--name-only", ref, "--", SUBPATH])
    if rc != 0:
        raise RuntimeError(f"git ls-tree 失败: {out[:300]}")
    names = [n for n in out.split("\0") if n.strip()]
    blks = [n for n in names if n.lower().endswith(".blk")]
    prefix = SUBPATH + "/"
    root_blks = [n for n in blks if "/" not in n[len(prefix):]]
    sub_blks = [n for n in blks if "/" in n[len(prefix):]]
    return len(blks), len(root_blks), len(sub_blks), names


def _extract(ref: str, tmp: Path) -> None:
    """解包远端 blocknew 根目录的 *.blk 到 tmp（与 Rust list_blk_files 只读第一层一致）。

    远端还含 LastSync/ 子目录（历史快照，243 个子目录 blk），Rust 不递归读取，
    且其中 227 个与根目录同名，解包会相互覆盖，故用 tar --exclude 排除子目录，
    只保留根目录 234 个权威 .blk。
    """
    if tmp.exists():
        shutil.rmtree(tmp)
    tmp.mkdir(parents=True, exist_ok=True)
    # git archive <ref> <subpath> | tar -x -C <tmp> --strip-components=3
    # 归档内路径为 tdx/T0002/blocknew/<file>，strip 3 层后 file 直接落在 tmp 根。
    # --exclude='/LastSync/*' 排除历史子目录，保持与 Rust 只读第一层口径一致。
    p1 = subprocess.Popen(["git", "-C", MI_FAV_REPO, "archive", ref, SUBPATH],
                          stdout=subprocess.PIPE, stderr=subprocess.PIPE)
    p2 = subprocess.Popen(["tar", "-x", "-C", str(tmp), "--strip-components=3",
                           "--exclude=LastSync"],
                          stdin=p1.stdout, stdout=subprocess.PIPE, stderr=subprocess.PIPE)
    p1.stdout.close()
    _, err2 = p2.communicate()
    _, err1 = p1.communicate()
    if p1.returncode != 0 or p2.returncode != 0:
        raise RuntimeError(f"git archive/tar 失败: {(err1 or err2).decode('utf-8', 'ignore')[:300]}")


def sync(dry_run: bool = False) -> dict:
    start = time.time()
    ref = f"{REMOTE}/{BRANCH}"
    sha = _fetch()
    n_blk, n_root, n_sub, names = _archive_count(ref)
    if n_blk == 0:
        raise RuntimeError(f"远端 {ref}:{SUBPATH} 无 .blk 文件，拒绝清空本地目录")

    if dry_run:
        return {
            "ok": True, "dry_run": True, "synced_at": _now(),
            "remote_commit": sha, "remote_blk": n_blk,
            "root_blk": n_root, "sub_blk": n_sub,
            "dest": str(DEST), "elapsed_s": round(time.time() - start, 3),
        }

    tmp = DEST.parent / (DEST.name + ".tmp")
    _extract(ref, tmp)
    actual = sum(1 for f in tmp.iterdir() if f.is_file() and f.suffix.lower() == ".blk")
    if actual == 0:
        shutil.rmtree(tmp, ignore_errors=True)
        raise RuntimeError("解包后无 .blk，拒绝替换")

    # 原子替换：以远端为准
    backup = DEST.parent / (DEST.name + ".old")
    if backup.exists():
        shutil.rmtree(backup, ignore_errors=True)
    if DEST.exists():
        DEST.rename(backup)
    tmp.rename(DEST)
    if backup.exists():
        shutil.rmtree(backup, ignore_errors=True)

    state = {
        "ok": True, "synced_at": _now(), "remote_commit": sha,
        "remote_blk": n_blk, "root_blk": n_root, "sub_blk": n_sub,
        "local_blk": actual,
        "source": f"https://github.com/zengjuly/mi_fav/tree/main/{SUBPATH}",
        "dest": str(DEST), "elapsed_s": round(time.time() - start, 3),
    }
    _write_state(state)
    return state


def main() -> int:
    ap = argparse.ArgumentParser()
    ap.add_argument("--status", action="store_true", help="仅打印当前同步状态")
    ap.add_argument("--dry-run", action="store_true", help="只 fetch + 统计，不落盘")
    args = ap.parse_args()

    if args.status:
        print(json.dumps(_read_state(), ensure_ascii=False, indent=2))
        return 0

    # flock 防并发（cron 30 分钟 + 手动触发可能撞车）
    DEST.parent.mkdir(parents=True, exist_ok=True)
    with open(LOCK_FILE, "w") as lf:
        try:
            fcntl.flock(lf, fcntl.LOCK_EX | fcntl.LOCK_NB)
        except BlockingIOError:
            print(json.dumps({"ok": False, "error": "另一个同步进程正在运行"}, ensure_ascii=False))
            return 0
        try:
            result = sync(dry_run=args.dry_run)
            print(json.dumps(result, ensure_ascii=False))
            return 0 if result.get("ok") else 1
        except Exception as e:  # noqa: BLE001
            err = {"ok": False, "error": str(e)[:400], "synced_at": _now()}
            if not args.dry_run:
                _write_state(err)
            print(json.dumps(err, ensure_ascii=False), file=sys.stderr)
            return 1


if __name__ == "__main__":
    sys.exit(main())

#!/usr/bin/env python3
"""mystery.services.mifav_sync — 配置驱动的 mi_fav 配置同步（实例无关）。

W146：把 W145 的 O1 专用同步脚本升级为 czsc_mi 内置能力。

设计原则（用户要求「不关注有几个部署实例，只根据配置同步配置」）：
  * 代码里没有任何 o1/o2/alt 主机硬编码；实例名只来自 MI_FAV_INSTANCE 环境变量；
  * 同步哪些文件、写到仓库哪个路径，全部由 config/mifav_sync.yaml 的 items 声明；
  * 各机差异（instance 名、本机路径、token 位置）由 .stockrc 注入环境变量；
  * 真相源 watchlist 用 only: 限定，杜绝 O2 的 249 只覆盖 O1 的 251 只；
  * 新增实例：只需在 .stockrc 设 MI_FAV_INSTANCE + 路径，clone 仓库、放 token、加 cron，
    不改代码、不改同步清单模板。

CLI：
  czsc-mi mifav-sync [--dry-run] [--config PATH] [--instance NAME]
"""
from __future__ import annotations

import os
import re
import shutil
import subprocess
import sys
import time
from pathlib import Path
from typing import Any, Dict, List, Optional

_ENV_RE = re.compile(r"\$\{([^}]+)\}")


def _expand(value: Any) -> Any:
    """递归展开 ${VAR} / ${VAR:-default}；未设置的 VAR 展开为空串。"""
    def repl(m: "re.Match[str]") -> str:
        expr = m.group(1)
        if ":-" in expr:
            name, default = expr.split(":-", 1)
            return os.environ.get(name.strip(), default)
        return os.environ.get(expr.strip(), "")
    if isinstance(value, dict):
        return {k: _expand(v) for k, v in value.items()}
    if isinstance(value, list):
        return [_expand(v) for v in value]
    if isinstance(value, str):
        return _ENV_RE.sub(repl, value)
    return value


def _repo_root() -> str:
    """czsc_mi 仓库根：优先 CZSC_MI_ROOT，否则从本文件位置推导。"""
    return os.environ.get("CZSC_MI_ROOT") or os.path.dirname(
        os.path.dirname(os.path.dirname(os.path.abspath(__file__))))


def load_sync_config(path: Optional[str] = None) -> Dict[str, Any]:
    """加载同步清单（YAML），展开环境变量占位符。

    路径优先级：显式 path > MI_FAV_SYNC_CONFIG > <repo>/config/mifav_sync.yaml。
    """
    import yaml
    p = (path or os.environ.get("MI_FAV_SYNC_CONFIG")
         or os.path.join(_repo_root(), "config", "mifav_sync.yaml"))
    with open(p, encoding="utf-8") as f:
        raw = yaml.safe_load(f) or {}
    return _expand(raw)


def resolve_items(cfg: Dict[str, Any], instance: str) -> List[Dict[str, Any]]:
    """按实例过滤同步项，返回 [{src, dst, optional}]（纯函数，便于单测）。

    * 有 only 且 instance 不在其中 -> 跳过（用于保护真相源 watchlist）；
    * src/dst 任一为空 -> 跳过（未注入路径的实例自然不同步该项）。
    """
    out: List[Dict[str, Any]] = []
    for it in cfg.get("items", []):
        only = it.get("only")
        if only and instance not in only:
            continue
        src = it.get("src") or ""
        dst = it.get("dst") or ""
        if not src or not dst:
            continue
        out.append({"src": src, "dst": dst,
                    "optional": bool(it.get("optional", False))})
    return out


def _read_token(cfg: Dict[str, Any]) -> str:
    tf = (cfg.get("repo") or {}).get("token_file", "")
    if not tf:
        return ""
    try:
        return Path(os.path.expanduser(tf)).read_text(encoding="utf-8").strip()
    except OSError:
        return ""


def _run_git(repo_dir: str, args: List[str], timeout: int = 300):
    try:
        r = subprocess.run(["git", "-C", repo_dir] + args,
                           capture_output=True, text=True, timeout=timeout)
        return r.returncode, (r.stdout + r.stderr).strip()
    except subprocess.TimeoutExpired:
        return 124, "git timeout"


def _auth_url(url: str, token: str) -> str:
    if not token or not url.startswith("https://"):
        return url
    return url.replace("https://", f"https://x-access-token:{token}@", 1)


def _ensure_clone(cfg: Dict[str, Any], token: str, emit):
    d = (cfg.get("repo") or {}).get("dir", "")
    url = (cfg.get("repo") or {}).get("url", "")
    if os.path.isdir(os.path.join(d, ".git")):
        return True, "exists"
    parent = os.path.dirname(d)
    if parent:
        os.makedirs(parent, exist_ok=True)
    auth = _auth_url(url, token)
    env = os.environ.copy()
    env["GIT_TERMINAL_PROMPT"] = "0"
    try:
        r = subprocess.run(["git", "clone", "-q", auth, d],
                           capture_output=True, text=True, env=env, timeout=300)
    except subprocess.TimeoutExpired:
        return False, "clone timeout"
    if r.returncode != 0:
        return False, (r.stderr or "clone failed").strip()
    # remote 改回无 token 的干净 URL，明文不落 .git/config
    _run_git(d, ["remote", "set-url", "origin", url])
    emit(f"已 clone 仓库到 {d}")
    return True, "cloned"


def _same_file(a: str, b: str) -> bool:
    try:
        return os.path.isfile(b) and Path(a).read_bytes() == Path(b).read_bytes()
    except OSError:
        return False


def sync_to_repo(cfg: Dict[str, Any], dry_run: bool = False,
                 instance: Optional[str] = None, verbose: bool = True) -> Dict[str, Any]:
    """按配置同步本机文件到 mi_fav：pull --rebase -> 复制 -> 有差异才 commit+push。

    返回结构：{ok, status, changed, log, error}。status ∈
    pushed / no_change / dry_run。running 时不写库，纯文件+git 操作。
    """
    inst = instance or os.environ.get("MI_FAV_INSTANCE") or cfg.get("instance", "")
    log: List[str] = []

    def emit(s: str) -> None:
        log.append(s)
        if verbose:
            print(s, flush=True)

    if not inst:
        return {"ok": False, "status": "error", "changed": [], "log": log,
                "error": "MI_FAV_INSTANCE 未设置（请在 .stockrc export）"}
    repo = cfg.get("repo") or {}
    d, url = repo.get("dir", ""), repo.get("url", "")
    branch = repo.get("branch", "main")
    if not d or not url:
        return {"ok": False, "status": "error", "changed": [], "log": log,
                "error": "repo.dir / repo.url 未配置"}

    items = resolve_items(cfg, inst)
    token = _read_token(cfg)
    auth = _auth_url(url, token)
    emit(f"[{inst}] 同步清单 {len(items)} 项 -> {url}")

    ok, msg = _ensure_clone(cfg, token, emit)
    if not ok:
        return {"ok": False, "status": "error", "changed": [], "log": log,
                "error": f"clone 失败: {msg}"}

    # 清理工作区里可能残留的未提交改动（例如旧版 dry-run 误写入、或上次中断）。
    # 本仓库由本模块独占写入，这些改动都是待同步文件的副本，丢弃后由本次重新生成，安全。
    # checkout 处理已跟踪文件的改动；clean 删除未跟踪的同步文件副本（否则这些文件
    # 会因 _same_file 命中而被误判为「无变化」，导致新增实例的配置永远推不上去）。
    _run_git(d, ["checkout", "--", "."])
    _run_git(d, ["clean", "-fd"])

    # 先同步远端，避免与其他实例并发 push 冲突
    rc, out = _run_git(d, ["-c", f"url.{auth}.insteadOf={url}",
                           "pull", "--rebase", "origin", branch])
    if rc != 0:
        return {"ok": False, "status": "error", "changed": [], "log": log,
                "error": f"pull --rebase 失败: {out[:300]}"}

    changed: List[str] = []
    missing: List[str] = []
    for it in items:
        src = it["src"]
        if not os.path.isfile(src):
            if it["optional"]:
                emit(f"跳过(不存在/可选): {src}")
                continue
            missing.append(src)
            continue
        dst = os.path.join(d, it["dst"])
        if _same_file(src, dst):
            continue
        if dry_run:
            # dry-run 绝不写仓库：只记录待变更项
            changed.append(it["dst"])
            emit(f"[dry-run] 将变更: {it['dst']}")
            continue
        parent = os.path.dirname(dst)
        if parent:
            os.makedirs(parent, exist_ok=True)
        shutil.copyfile(src, dst)
        changed.append(it["dst"])
        emit(f"变更: {it['dst']}")

    if missing:
        return {"ok": False, "status": "error", "changed": changed, "log": log,
                "error": f"必需源文件缺失: {missing}"}
    if dry_run:
        emit(f"dry-run：{len(changed)} 项待同步，未写仓库")
        return {"ok": True, "status": "dry_run", "changed": changed, "log": log}
    if not changed:
        emit("无变化，跳过提交")
        return {"ok": True, "status": "no_change", "changed": [], "log": log}

    # 只提交本次变更的 dst，避免误提交仓库里其他人的文件
    _run_git(d, ["add", "--"] + changed)
    msg_commit = (f"chore(mifav): {inst} 同步本机配置 "
                  f"({len(changed)} 项) {time.strftime('%Y-%m-%d %H:%M')}")
    rc, out = _run_git(d, ["-c", "user.name=mi-fav-bot",
                           "-c", "user.email=bot@local",
                           "commit", "-m", msg_commit])
    if rc != 0:
        if "nothing to commit" in out:
            emit("无实际差异，跳过提交")
            return {"ok": True, "status": "no_change", "changed": [], "log": log}
        return {"ok": False, "status": "error", "changed": changed, "log": log,
                "error": f"commit 失败: {out[:300]}"}

    push_err = ""
    for attempt in range(3):
        rc, out = _run_git(d, ["push", auth, branch])
        if rc == 0:
            emit(f"已提交并推送: {msg_commit}")
            return {"ok": True, "status": "pushed", "changed": changed, "log": log}
        push_err = out[:300]
        emit(f"push 第 {attempt + 1} 次失败，pull --rebase 后重试")
        _run_git(d, ["-c", f"url.{auth}.insteadOf={url}",
                     "pull", "--rebase", "origin", branch])
    return {"ok": False, "status": "error", "changed": changed, "log": log,
            "error": f"push 失败: {push_err}"}


class _SyncLock:
    """W149 跨进程互斥：让「改后立即同步」与每小时 cron 串行，避免并发 push 冲突。

    用 /tmp 下的 flock 文件按 instance 区分；拿不到 fcntl 的平台退化为无锁。
    """
    def __init__(self, instance: str):
        self.path = os.path.join("/tmp", f"mifav_sync_{instance or 'default'}.lock")
        self.fh = None

    def __enter__(self):
        try:
            import fcntl
            self.fh = open(self.path, "a+")
            fcntl.flock(self.fh.fileno(), fcntl.LOCK_EX)
        except Exception:  # noqa: BLE001
            self.fh = None
        return self

    def __exit__(self, *_exc):
        if self.fh is not None:
            try:
                import fcntl
                fcntl.flock(self.fh.fileno(), fcntl.LOCK_UN)
            finally:
                self.fh.close()
                self.fh = None
        return False


def cmd_mifav_sync(args) -> int:
    """CLI: czsc-mi mifav-sync"""
    cfg = load_sync_config(getattr(args, "config", None))
    inst = getattr(args, "instance", None) or os.environ.get("MI_FAV_INSTANCE") or ""
    with _SyncLock(inst):
        result = sync_to_repo(cfg, dry_run=getattr(args, "dry_run", False),
                              instance=getattr(args, "instance", None))
    if not result.get("ok"):
        print(f"[mifav-sync] 失败: {result.get('error')}", file=sys.stderr)
        return 1
    if getattr(args, "json", False):
        import json
        print(json.dumps(result, ensure_ascii=False, indent=2))
    return 0


def register(subparsers) -> None:
    """把 mifav-sync 子命令注册到 czsc-mi 的 argparse subparsers。"""
    p = subparsers.add_parser(
        "mifav-sync",
        help="W146：配置驱动同步本机配置到私有仓库 mi_fav（实例无关）")
    p.add_argument("--config", help="同步清单路径（默认 config/mifav_sync.yaml）")
    p.add_argument("--dry-run", action="store_true", help="只预览变更，不写仓库")
    p.add_argument("--instance", help="覆盖 MI_FAV_INSTANCE（调试用）")
    p.add_argument("--reason", default="", help="触发来源标注（仅日志，W149）")
    p.add_argument("--json", action="store_true", help="输出结构化 JSON")
    p.set_defaults(func=cmd_mifav_sync)

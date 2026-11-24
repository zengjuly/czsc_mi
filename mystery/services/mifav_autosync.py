"""mystery.services.mifav_autosync — 自选股写盘后自动触发 mi_fav 同步（W149）。

需求（用户）：「自选股修改后立即推送到 git 远端，并定时从服务器同步」。
定时部分由每小时 cron 的 `czsc-mi mifav-sync` 承担；本模块补上「改后立即推」。

设计要点：
  * 只在自选股文件真正被用户修改（_write_items notify=True）后触发；
    「读时升级写回」显式 notify=False，避免首次加载误推默认 6 只覆盖远端。
  * 内容指纹（sha256）比对，相同内容不重复起进程，天然防抖/幂等。
  * 后台独立进程执行 czsc-mi mifav-sync（pull --rebase + push 全部配置），
    自带 set -a; source .stockrc，不依赖 Web 父进程环境。
  * 可开关：MI_FAV_AUTOSYNC=0 关闭；未配置 MI_FAV_INSTANCE 视为非部署环境，跳过。
  * 全程 try/except，任何异常只记日志，绝不影响自选股保存主流程。
  * 并发安全由 CLI 层 flock 保证（mifav_sync.cmd_mifav_sync）。
"""
from __future__ import annotations

import hashlib
import logging
import os
import shlex
import subprocess
import sys
import time
from pathlib import Path

logger = logging.getLogger(__name__)

_REPO_ROOT = os.environ.get("CZSC_MI_ROOT") or os.path.dirname(
    os.path.dirname(os.path.dirname(os.path.abspath(__file__))))


def _stockrc_env(stockrc_path: str) -> dict:
    """解析 .stockrc 中的 export KEY=VALUE（去掉引号），返回键值字典。

    不 source、不执行命令，纯文本解析，安全且无副作用。供无环境变量的
    Web 进程（如 O2）自己解析出 MI_FAV_INSTANCE / MI_FAV_AUTOSYNC。
    """
    env = {}
    if not stockrc_path:
        return env
    try:
        for line in Path(stockrc_path).read_text(encoding="utf-8",
                                                  errors="ignore").splitlines():
            line = line.strip()
            if not line or line.startswith("#"):
                continue
            if line.startswith("export "):
                line = line[len("export "):].strip()
            if "=" not in line:
                continue
            k, v = line.split("=", 1)
            k = k.strip()
            v = v.strip().strip('"').strip("'")
            if k.startswith("MI_FAV_"):
                env[k] = v
    except OSError:
        pass
    return env


def _autosync_enabled(stockrc_env: dict) -> bool:
    # 父进程环境优先，其次 .stockrc，默认开启
    v = os.environ.get("MI_FAV_AUTOSYNC",
                       stockrc_env.get("MI_FAV_AUTOSYNC", "1")).strip().lower()
    return v not in ("0", "false", "no", "off", "disabled")


def _find_stockrc() -> str:
    """定位含 MI_FAV_INSTANCE 的 .stockrc，优先显式环境变量。

    覆盖各机布局：
      O1 repo=/home/ubuntu/stock/czsc_mi -> stockrc=/home/ubuntu/stock/.stockrc（父）
      O2 repo=/home/ubuntu/stock/czsc_mi -> stockrc=/home/ubuntu/.stockrc（父父）
      ALT repo=/opt/stock/czsc_mi        -> stockrc=/opt/stock/.stockrc（父）
    """
    explicit = os.environ.get("MI_FAV_STOCKRC", "").strip()
    cands = [
        os.path.join(_REPO_ROOT, "..", ".stockrc"),
        os.path.join(_REPO_ROOT, "..", "..", ".stockrc"),
        os.path.join(_REPO_ROOT, ".stockrc"),
        os.path.expanduser("~/.stockrc"),
    ]
    if explicit:
        cands.insert(0, explicit)
    seen = set()
    for p in cands:
        p = os.path.abspath(p)
        if p in seen or not os.path.isfile(p):
            continue
        seen.add(p)
        try:
            txt = Path(p).read_text(encoding="utf-8", errors="ignore")
        except OSError:
            continue
        if "MI_FAV_INSTANCE" in txt:
            return p
    return ""


def _log_path() -> str:
    p = os.path.join(_REPO_ROOT, "data", "logs", "mifav_autosync.log")
    try:
        os.makedirs(os.path.dirname(p), exist_ok=True)
    except OSError:
        pass
    return p


def _state_path(watchlist_path: str, state_key: str = "") -> str:
    """防抖状态文件。默认沿用目录级文件名（watchlist 历史行为不变）；
    W161 观测规则传 state_key="watch_rules"，避免与同目录的 watchlist
    共用 state 导致两者 hash 互相覆盖、触发判断错乱。"""
    name = ".mifav_autosync_state.json"
    if state_key:
        name = f".mifav_autosync_state.{state_key}.json"
    return os.path.join(os.path.dirname(os.path.abspath(watchlist_path)), name)


def _fingerprint(watchlist_path: str) -> str:
    try:
        return hashlib.sha256(Path(watchlist_path).read_bytes()).hexdigest()
    except OSError:
        return ""


def _read_state(path: str) -> dict:
    try:
        import json
        return json.loads(Path(path).read_text(encoding="utf-8"))
    except Exception:
        return {}


def _write_state(path: str, state: dict) -> None:
    try:
        import json
        Path(path).write_text(json.dumps(state, ensure_ascii=False), encoding="utf-8")
    except OSError:
        pass


def maybe_trigger(watchlist_path: str, reason: str = "", state_key: str = "") -> bool:
    """自选股写盘后调用。返回是否真的拉起了一个后台同步进程。

    永不抛异常——调用方（watchlist 写盘主流程）完全无感。
    """
    try:
        # 优先自己定位并解析 .stockrc，不依赖 Web 父进程是否 source 过环境
        # （O2 的 Web 进程就没有 MI_FAV_* 环境变量，必须自给自足）。
        stockrc = _find_stockrc()
        rc_env = _stockrc_env(stockrc)
        if not _autosync_enabled(rc_env):
            logger.debug("mifav autosync 关闭（MI_FAV_AUTOSYNC）")
            return False
        inst = (os.environ.get("MI_FAV_INSTANCE", "").strip()
                or rc_env.get("MI_FAV_INSTANCE", "").strip())
        if not inst:
            logger.debug("mifav autosync 跳过：MI_FAV_INSTANCE 未设置（非部署环境）")
            return False
        fp = _fingerprint(watchlist_path)
        if not fp:
            return False
        state_path = _state_path(watchlist_path, state_key)
        state = _read_state(state_path)
        if state.get("hash") == fp:
            return False
        if not stockrc:
            logger.warning("mifav autosync 跳过：找不到含 MI_FAV_INSTANCE 的 .stockrc")
            return False
        py = sys.executable or "python3"
        seg = [
            "set -a",
            f"source {shlex.quote(stockrc)}",
            "set +a",
            f"cd {shlex.quote(_REPO_ROOT)}",
            f"exec {shlex.quote(py)} -m mystery.apps.cli mifav-sync "
            f"--reason {shlex.quote(reason or 'auto')}",
        ]
        cmd = "; ".join(seg)
        log = _log_path()
        with open(log, "a", encoding="utf-8") as lf:
            lf.write(f"\n=== {time.strftime('%Y-%m-%d %H:%M:%S')} trigger({reason}) "
                     f"instance={inst} ===\n")
            lf.flush()
            subprocess.Popen(
                ["/bin/bash", "-c", cmd],
                stdin=subprocess.DEVNULL, stdout=lf, stderr=subprocess.STDOUT,
                start_new_session=True, close_fds=True,
            )
        _write_state(state_path, {
            "hash": fp, "at": time.strftime("%Y-%m-%d %H:%M:%S"),
            "instance": inst, "reason": reason,
        })
        return True
    except Exception as e:  # noqa: BLE001
        logger.debug(f"mifav autosync 触发异常（已忽略）: {e}")
        return False

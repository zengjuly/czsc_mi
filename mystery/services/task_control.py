"""mystery.services.task_control — W190：后台任务终止控制（Web 入口支撑）。

背景
----
此前后台扫描/同步任务一旦启动，用户没有任何「停止」手段——只能 SSH 上去
手工 kill，或等它自己跑完。本次全市场扫描因 W186 逐票补财务慢到近 2 小时，
用户被迫中断进程，且台账还停在 running。

本模块提供统一的 ``stop_task(task_id)``：

* 校验 task_id（8 位 hex，防命令注入）；
* 优先 ``systemctl --user stop czsc-mi-scan-{id}``（W88 systemd transient unit）；
* 回退 ``pkill -f '--bg-task-id {id}'``（Popen 独立进程）；
* 把 bg_task_log 台账 running → interrupted（标注「用户终止」）；
* 结果与错误信息结构化返回，供 Web 页面渲染。

纯逻辑（校验、unit 名、argv 构造）可单测；实际 kill 走 subprocess，失败不致命。
"""
from __future__ import annotations

import logging
import re
import shutil
import subprocess
from typing import Any, Dict, List, Optional

logger = logging.getLogger(__name__)

# task_id 由 components._bg_launch 用 uuid4().hex[:8] 生成——严格 8 位 hex。
_TASK_ID_RE = re.compile(r"^[0-9a-fA-F]{8}$")


def valid_task_id(task_id: str) -> bool:
    """防注入：只允许 8 位十六进制任务 id。"""
    return bool(task_id and _TASK_ID_RE.match(str(task_id)))


def unit_name(task_id: str) -> str:
    """W88 扫描 unit 名（与 scan_launcher.unit_name 同口径）。"""
    return f"czsc-mi-scan-{task_id}"


def _systemctl(args: List[str], timeout: int = 10) -> subprocess.CompletedProcess:
    exe = shutil.which("systemctl") or "systemctl"
    return subprocess.run([exe, "--user"] + args, capture_output=True,
                          text=True, timeout=timeout)


def _pkill(task_id: str) -> int:
    """回退：按 --bg-task-id 精确匹配杀独立 CLI 进程（含其 worker）。

    用 ``pkill -f`` 会匹配到命令行含该串的进程；task_id 已校验为 hex，
    不会误伤。返回被匹配的进程数（0 表示没有匹配，非错误）。
    """
    exe = shutil.which("pkill") or "pkill"
    try:
        # 匹配串不能以 '--' 开头（否则被 pkill 当成自己的选项 → exit 2）。
        # 用 `czsc-mi.*bg-task-id <id>` 限定只匹配 CLI 进程本身，避免命中
        # 执行 pkill 的 shell（其命令行也含 task_id 字样）。
        r = subprocess.run([exe, "-f", f"czsc-mi.*bg-task-id {task_id}"],
                           capture_output=True, text=True, timeout=10)
        # pkill: 0=杀到, 1=无匹配
        return 0 if r.returncode in (0, 1) else r.returncode
    except Exception as e:  # noqa: BLE001
        logger.warning(f"[task_control] pkill 失败: {str(e)[:80]}")
        return -1


def stop_task(task_id: str, *, db_path: Optional[str] = None,
              mark_interrupted: bool = True) -> Dict[str, Any]:
    """终止一个后台任务（systemd unit + 进程回退 + 台账标记）。

    :param task_id: 8 位 hex 任务 id
    :param db_path: 生产库路径（None 时由 bg_task_log 解析）
    :param mark_interrupted: 是否把台账 running 标记为 interrupted
    :return: {ok, task_id, systemd, pkill, ledger, note}
    """
    out: Dict[str, Any] = {
        "ok": False, "task_id": task_id, "systemd": "skipped",
        "pkill": "skipped", "ledger": 0, "note": "",
    }
    if not valid_task_id(task_id):
        out["note"] = "非法任务 id（需 8 位十六进制）"
        return out

    # 1) systemd transient unit
    try:
        r = _systemctl(["is-active", unit_name(task_id)])
        active = (r.stdout or "").strip() == "active"
        if active:
            s = _systemctl(["stop", unit_name(task_id)])
            out["systemd"] = "stopped" if s.returncode == 0 else "failed"
            if s.returncode != 0:
                out["note"] = f"systemd stop 失败: {(s.stderr or '').strip()[:80]}"
        else:
            out["systemd"] = "inactive"
    except Exception as e:  # noqa: BLE001
        out["systemd"] = f"unavailable: {str(e)[:60]}"

    # 2) 进程回退（systemd 未接管或 Popen 模式）
    try:
        rc = _pkill(task_id)
        out["pkill"] = "ok" if rc == 0 else f"failed:{rc}"
    except Exception as e:  # noqa: BLE001
        out["pkill"] = f"error: {str(e)[:60]}"

    # 3) 台账标记
    if mark_interrupted:
        try:
            from . import bg_task_log as _btl
            path = db_path or _btl.db_path_of()
            import sqlite3
            conn = sqlite3.connect(path, timeout=30)
            try:
                cur = conn.execute(
                    "UPDATE bg_task_log SET status='interrupted', "
                    "error=CASE WHEN error='' OR error IS NULL THEN ? "
                    "ELSE error END, updated_at=? "
                    "WHERE id=? AND status='running'",
                    ("用户手动终止（Web 数据维护）",
                     _btl._ts(), task_id))
                conn.commit()
                out["ledger"] = cur.rowcount or 0
            finally:
                conn.close()
        except Exception as e:  # noqa: BLE001
            logger.warning(f"[task_control] 台账标记失败: {str(e)[:80]}")

    killed = out["systemd"] in ("stopped", "inactive") or out["pkill"] == "ok"
    out["ok"] = killed
    if not out["note"]:
        out["note"] = ("已终止任务" if killed else "未找到运行中的任务进程"
                       "（可能已自行结束）")
    return out


def running_tasks(db_path: Optional[str] = None, limit: int = 20) -> List[Dict[str, Any]]:
    """列出台账里 running 的任务（供 Web 面板展示终止按钮）。"""
    from . import bg_task_log as _btl
    path = db_path or _btl.db_path_of()
    import sqlite3
    try:
        conn = sqlite3.connect(path, timeout=30)
        try:
            cur = conn.execute(
                "SELECT id,label,status,done,total,stage,created_at,updated_at,"
                "scan_type FROM bg_task_log WHERE status='running' "
                "ORDER BY created_at DESC LIMIT ?", (int(limit),))
            cols = [d[0] for d in cur.description]
            return [dict(zip(cols, r)) for r in cur.fetchall()]
        finally:
            conn.close()
    except Exception as e:  # noqa: BLE001
        logger.warning(f"[task_control] 读取运行中任务失败: {str(e)[:80]}")
        return []


__all__ = ["valid_task_id", "unit_name", "stop_task", "running_tasks"]

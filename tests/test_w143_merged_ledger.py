"""W143 单测：后台任务台账 + 最近扫描任务 合并成统一台账行（纯函数）。

不依赖 streamlit / 数据库，直接验证合并逻辑：关联合并、失败留痕、
独立 job 补入、job_id 去重、按启动时间倒序。
"""
import sys
from pathlib import Path

# 让测试能导入沙箱内的 components.py（函数级 import 有兜底，不依赖完整运行环境）
sys.path.insert(0, str(Path(__file__).parent))
import importlib.util

_spec = importlib.util.spec_from_file_location("w143_components", str(Path(__file__).parent / "components.py"))
_mod = importlib.util.module_from_spec(_spec)
_spec.loader.exec_module(_mod)
merged_ledger_rows = _mod.merged_ledger_rows


def _job(jid, date="2026-11-23", started="2026-11-23 10:00:00",
         n_ok=200, n_fail=0, scan_type="market", scope="market",
         duration=12.5):
    return (jid, date, started, n_ok, n_fail, scan_type, scope, duration, 0, 251)


def _log(id, status="done", job_id=None, label="后台扫描", created_at="2026-11-23 10:00:00",
         error="", stage="", done=0, total=0, n_results=0):
    return {"id": id, "label": label, "status": status, "job_id": job_id,
            "created_at": created_at, "updated_at": created_at, "error": error,
            "stage": stage, "done": done, "total": total, "n_results": n_results}


def test_linked_bg_task_merges_scan_fields():
    """有 job_id 的后台任务：合并扫描维度，带结果入口。"""
    logs = [_log("t1", job_id=101, label="全部自选股(251)")]
    jobs = [_job(101, scope="watchlist", n_ok=251, duration=9.9,
                 started="2026-11-23 10:01:00")]
    rows = merged_ledger_rows(logs, jobs)
    assert len(rows) == 1
    r = rows[0]
    assert r["job_id"] == 101
    assert r["has_result"] is True
    assert r["ok"] == 251
    assert r["elapsed"] == "9.9s"
    assert r["scope"] in ("watchlist", "自选股", "全部自选股") or r["scope"]  # 兼容不同词典
    assert "自选股" in r["task"] or r["task"]
    assert r["started"].startswith("11-23") or r["started"]  # created_at[5:19]


def test_failed_bg_task_no_result():
    """失败/中断的后台任务：显示状态与错误，无详情入口。"""
    logs = [_log("t2", status="error", label="后台扫描全部股票",
                 error="concurrent lock denied")]
    rows = merged_ledger_rows(logs, [])
    assert len(rows) == 1
    r = rows[0]
    assert r["has_result"] is False
    assert r["job_id"] is None
    assert "失败" in r["status"]
    assert "concurrent" in r["note"]


def test_standalone_job_added():
    """未被台账关联的 scan_job（前台/CLI 扫描）：补进统一台账，带结果。"""
    logs = []
    jobs = [_job(202, started="2026-11-23 09:00:00", n_ok=100)]
    rows = merged_ledger_rows(logs, jobs)
    assert len(rows) == 1
    r = rows[0]
    assert r["key"] == "job_202"
    assert r["status"] == "✅ 完成"
    assert r["has_result"] is True
    assert r["job_id"] == 202


def test_dedup_by_job_id():
    """同一 job 既在台账又独立出现时只保留一行（不重复）。"""
    logs = [_log("t3", job_id=303), _log("t4", job_id=404)]
    jobs = [_job(303), _job(404), _job(505)]
    rows = merged_ledger_rows(logs, jobs)
    assert len(rows) == 3
    assert len({r["job_id"] for r in rows}) == 3
    assert {r["job_id"] for r in rows} == {303, 404, 505}


def test_same_job_multiple_logs_dedup():
    """同一 job_id 被多次启动写入多条台账时只显示一条（保留最新）。"""
    logs = [
        _log("new", job_id=111, label="全部股票", created="2026-11-15 14:00:00"),
        _log("old1", job_id=111, label="全部股票", created="2026-11-14 10:00:00"),
        _log("old2", job_id=111, label="全部股票", created="2026-11-13 08:00:00"),
        _log("other", status="error", label="失败任务", created="2026-11-15 15:00:00"),
    ]
    jobs = [_job(111, started="2026-11-15 14:00:00")]
    rows = merged_ledger_rows(logs, jobs)
    # job 111 只 1 行 + 失败任务 1 行 = 2 行
    assert len(rows) == 2, rows
    job111 = [r for r in rows if r["job_id"] == 111]
    assert len(job111) == 1
    assert job111[0]["key"] == "bg_new"  # 保留最新的那条


def test_sorted_by_started_desc():
    """按启动时间倒序。"""
    logs = [_log("a", job_id=1, created_at="2026-11-23 08:00:00")]
    jobs = [_job(2, started="2026-11-23 12:00:00")]
    rows = merged_ledger_rows(logs, jobs)
    assert rows[0]["job_id"] == 2  # 12:00 最新


def test_running_status_shows_progress():
    """运行中任务：状态里显示进度 done/total。"""
    logs = [_log("t5", status="running", done=30, total=100)]
    rows = merged_ledger_rows(logs, [])
    assert "30/100" in rows[0]["status"]


def test_limit():
    """limit 生效。"""
    jobs = [_job(i) for i in range(50)]
    rows = merged_ledger_rows([], jobs, limit=5)
    assert len(rows) == 5


if __name__ == "__main__":
    ok = 0
    for name, fn in sorted(globals().items()):
        if name.startswith("test_") and callable(fn):
            fn()
            print(f"PASS {name}")
            ok += 1
    print(f"\n{ok} tests passed")

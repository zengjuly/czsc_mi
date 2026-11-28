"""W190：后台任务终止 + 数据维护重建入口单测（零网络/零真实 kill）。"""
from __future__ import annotations


def test_valid_task_id():
    from mystery.services.task_control import valid_task_id
    assert valid_task_id("bdfd72e5") is True
    assert valid_task_id("ABCDEF12") is True
    assert valid_task_id("short") is False
    assert valid_task_id(";rm -rf /") is False  # 注入防护
    assert valid_task_id("") is False
    assert valid_task_id(None) is False


def test_unit_name():
    from mystery.services.task_control import unit_name
    from mystery.services.scan_launcher import unit_name as launcher_unit
    # 与 launcher 同口径，确保 stop 能命中
    assert unit_name("bdfd72e5") == "czsc-mi-scan-bdfd72e5"
    assert unit_name("bdfd72e5") == launcher_unit("bdfd72e5")


def test_stop_task_rejects_bad_id(tmp_path):
    from mystery.services.task_control import stop_task
    out = stop_task("../../etc/passwd", db_path=str(tmp_path / "x.db"))
    assert out["ok"] is False
    assert "非法" in out["note"]


def test_rebuild_targets_coverage():
    from mystery.services.data_rebuild import REBUILD_TARGETS, is_valid_target
    for t in ("indexes", "stocks", "sectors", "daily", "weekly",
              "monthly", "min30", "financial"):
        assert is_valid_target(t) is True
        assert "label" in REBUILD_TARGETS[t]
        assert "desc" in REBUILD_TARGETS[t]
    assert is_valid_target("bogus") is False


def test_run_rebuild_bad_target():
    from mystery.services.data_rebuild import run_rebuild
    out = run_rebuild("bogus")
    assert out["ok"] is False
    assert "未知" in out["note"]


def test_cli_rebuild_registered():
    """CLI 源码注册了 rebuild 子命令及其参数。"""
    import inspect
    from mystery.apps import cli
    src = inspect.getsource(cli.main)
    assert 'add_parser("rebuild"' in src
    assert '"--target"' in src
    assert "_cmd_rebuild" in src
    assert callable(cli._cmd_rebuild)


def test_scan_market_cfgnorm_marker(monkeypatch):
    """scan_market impl 预取成功后在 cfg 写标志（用纯函数验证路径存在）。"""
    import inspect
    from mystery.services import scan
    src = inspect.getsource(scan._scan_market_impl)
    assert "_w190_fin_prefetched" in src
    assert "prefetch_financials" in src

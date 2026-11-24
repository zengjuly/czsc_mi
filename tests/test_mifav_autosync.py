"""W149 单测：自选股写盘后自动触发 mi_fav 同步的钩子逻辑。"""
import os
import sys
from pathlib import Path

import pytest

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
from mystery.services import mifav_autosync as ma  # noqa: E402


class _FakePopen:
    calls = []

    def __init__(self, *a, **kw):
        _FakePopen.calls.append((a, kw))


@pytest.fixture
def env(monkeypatch, tmp_path):
    # 故意不设置 MI_FAV_INSTANCE 环境变量，模拟 O2 的 Web 进程（无 MI_FAV_*），
    # 验证钩子能自己从 .stockrc 解析出实例名。
    monkeypatch.delenv("MI_FAV_INSTANCE", raising=False)
    monkeypatch.delenv("MI_FAV_AUTOSYNC", raising=False)
    monkeypatch.setattr(ma, "_REPO_ROOT", str(tmp_path))
    monkeypatch.setattr(ma.subprocess, "Popen", _FakePopen)
    _FakePopen.calls = []
    rc = tmp_path / ".stockrc"
    rc.write_text("export MI_FAV_INSTANCE=o1\nexport MI_FAV_AUTOSYNC=1\n",
                  encoding="utf-8")
    monkeypatch.setattr(ma, "_find_stockrc", lambda: str(rc))
    wl = tmp_path / "watchlist.json"
    wl.write_text('[{"symbol":"sh600000"}]', encoding="utf-8")
    return wl


def test_disabled_by_env(env, monkeypatch):
    monkeypatch.setenv("MI_FAV_AUTOSYNC", "0")
    assert ma.maybe_trigger(str(env)) is False
    assert not _FakePopen.calls


def test_skip_without_instance(env, monkeypatch):
    # 环境变量与 .stockrc 都没有 instance 时跳过
    monkeypatch.delenv("MI_FAV_INSTANCE", raising=False)
    empty_rc = env.parent / "empty.stockrc"
    empty_rc.write_text("export MYSTERY_SERVER_NAME=X\n", encoding="utf-8")
    monkeypatch.setattr(ma, "_find_stockrc", lambda: str(empty_rc))
    assert ma.maybe_trigger(str(env)) is False
    assert not _FakePopen.calls


def test_stockrc_env_parsing(tmp_path):
    rc = tmp_path / ".stockrc"
    rc.write_text('# comment\nexport MI_FAV_INSTANCE="alt"\n'
                  'export MI_FAV_AUTOSYNC=0\nMYSTERY_SERVER_NAME=O1\n',
                  encoding="utf-8")
    parsed = ma._stockrc_env(str(rc))
    assert parsed.get("MI_FAV_INSTANCE") == "alt"
    assert parsed.get("MI_FAV_AUTOSYNC") == "0"
    assert "MYSTERY_SERVER_NAME" not in parsed  # 只认 MI_FAV_ 前缀


def test_trigger_spawns_background(env):
    assert ma.maybe_trigger(str(env), reason="add") is True
    assert len(_FakePopen.calls) == 1
    args, kw = _FakePopen.calls[0]
    cmd = args[0][2]  # ['/bin/bash', '-c', '<cmd>']
    assert "mifav-sync" in cmd
    assert "set -a" in cmd and "source" in cmd
    assert kw.get("start_new_session") is True


def test_same_content_no_retrigger(env):
    assert ma.maybe_trigger(str(env)) is True
    # 内容未变，第二次不应再拉起进程
    assert ma.maybe_trigger(str(env)) is False
    assert len(_FakePopen.calls) == 1


def test_changed_content_retriggers(env):
    assert ma.maybe_trigger(str(env)) is True
    env.write_text('[{"symbol":"sh600001"}]', encoding="utf-8")
    assert ma.maybe_trigger(str(env)) is True
    assert len(_FakePopen.calls) == 2


def test_no_stockrc_no_trigger(env, monkeypatch):
    monkeypatch.setattr(ma, "_find_stockrc", lambda: "")
    assert ma.maybe_trigger(str(env)) is False
    assert not _FakePopen.calls


def test_exception_never_leaks(env, monkeypatch):
    def boom(*a, **kw):
        raise RuntimeError("popen fail")
    monkeypatch.setattr(ma.subprocess, "Popen", boom)
    # 抛异常也要被吞掉，绝不向写盘主流程传播
    assert ma.maybe_trigger(str(env)) is False

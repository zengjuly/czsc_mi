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
    monkeypatch.setenv("MI_FAV_INSTANCE", "o1")
    monkeypatch.setenv("MI_FAV_AUTOSYNC", "1")
    monkeypatch.setattr(ma, "_REPO_ROOT", str(tmp_path))
    monkeypatch.setattr(ma.subprocess, "Popen", _FakePopen)
    _FakePopen.calls = []
    # 让 _find_stockrc 命中一个含 MI_FAV_INSTANCE 的假 stockrc
    rc = tmp_path / ".stockrc"
    rc.write_text("export MI_FAV_INSTANCE=o1\n", encoding="utf-8")
    monkeypatch.setattr(ma, "_find_stockrc", lambda: str(rc))
    wl = tmp_path / "watchlist.json"
    wl.write_text('[{"symbol":"sh600000"}]', encoding="utf-8")
    return wl


def test_disabled_by_env(env, monkeypatch):
    monkeypatch.setenv("MI_FAV_AUTOSYNC", "0")
    assert ma.maybe_trigger(str(env)) is False
    assert not _FakePopen.calls


def test_skip_without_instance(env, monkeypatch):
    monkeypatch.delenv("MI_FAV_INSTANCE")
    assert ma.maybe_trigger(str(env)) is False
    assert not _FakePopen.calls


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

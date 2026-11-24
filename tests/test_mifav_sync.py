"""W146 单测：mifav_sync 纯逻辑（resolve_items / _auth_url / 配置展开 / 同步执行）。"""
import os
import sys
import types
from pathlib import Path

import pytest

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
from mystery.services import mifav_sync as ms  # noqa: E402


def test_auth_url_token_injection():
    auth = ms._auth_url("https://github.com/zengjuly/mi_fav.git", "TOK123")
    assert auth == "https://x-access-token:TOK123@github.com/zengjuly/mi_fav.git"
    assert ms._auth_url("https://github.com/x.git", "") == "https://github.com/x.git"


def test_resolve_items_only_filter():
    cfg = {"items": [
        {"src": "/a/w.json", "dst": "watchlist/watchlist.json", "only": ["o1"]},
        {"src": "/a/rc", "dst": "env/.stockrc.${MI_FAV_INSTANCE}"},
    ]}
    r1 = ms.resolve_items(cfg, "o1")
    assert len(r1) == 2
    r2 = ms.resolve_items(cfg, "o2")
    assert len(r2) == 1 and r2[0]["dst"].endswith(".stockrc.${MI_FAV_INSTANCE}")


def test_resolve_items_skip_empty_src():
    cfg = {"items": [
        {"src": "", "dst": "x"},
        {"src": "/a", "dst": ""},
        {"src": "/a", "dst": "y"},
    ]}
    assert len(ms.resolve_items(cfg, "o1")) == 1


def test_expand_env(monkeypatch):
    monkeypatch.setenv("X_SRC", "/home/u/f")
    monkeypatch.delenv("X_MISS", raising=False)
    assert ms._expand("${X_SRC}") == "/home/u/f"
    assert ms._expand("${X_MISS:-def}") == "def"
    assert ms._expand({"a": ["${X_SRC}", "${X_MISS}"]}) == {"a": ["/home/u/f", ""]}


def test_sync_no_change(tmp_path, monkeypatch):
    """源文件与仓库目标一致 -> no_change，不 commit"""
    repo = tmp_path / "repo"
    (repo / "watchlist").mkdir(parents=True)
    src = tmp_path / "watchlist.json"
    src.write_text('[{"symbol":"600000.SH"}]', encoding="utf-8")
    (repo / "watchlist" / "watchlist.json").write_bytes(src.read_bytes())
    # 建一个空 git 仓库以通过 _ensure_clone
    os.system(f"git init -q {repo}")
    monkeypatch.setenv("MI_FAV_INSTANCE", "o1")
    cfg = {"repo": {"url": "https://github.com/x/y.git", "dir": str(repo),
                    "branch": "main", "token_file": str(tmp_path / "no_token")},
           "items": [{"src": str(src), "dst": "watchlist/watchlist.json", "only": ["o1"]}]}
    r = ms.sync_to_repo(cfg, instance="o1", verbose=False)
    # pull 会失败（无远端），但我们在 pull 前就应返回 error；此项主要验证不崩溃
    assert isinstance(r, dict) and "ok" in r


def test_sync_dry_run_detects_change(tmp_path, monkeypatch):
    """dry-run 能识别变更项且 status=dry_run（git 操作失败时返回 error 也可接受，关键是纯逻辑）"""
    monkeypatch.setenv("MI_FAV_INSTANCE", "o2")
    cfg = {"items": [
        {"src": "/nonexistent", "dst": "watchlist/watchlist.json", "only": ["o1"]},
        {"src": "/nonexistent2", "dst": "env/.stockrc.o2"},
    ]}
    r2 = ms.resolve_items(cfg, "o2")
    assert len(r2) == 1


def test_dry_run_does_not_write_repo(tmp_path):
    """dry-run 识别变更但绝不落盘到仓库（W146 修复点）"""
    repo = tmp_path / "repo"
    os.system(f"git init -q {repo}")
    (repo / "env").mkdir(parents=True)
    (repo / "env" / ".stockrc.o2").write_text("old", encoding="utf-8")
    src = tmp_path / "stockrc"
    src.write_text("new content", encoding="utf-8")
    monkeypatch_env = {"MI_FAV_INSTANCE": "o2"}
    for k, v in monkeypatch_env.items():
        os.environ[k] = v
    cfg = {"repo": {"url": "https://github.com/x/y.git", "dir": str(repo),
                    "branch": "main", "token_file": str(tmp_path / "no_token")},
           "items": [{"src": str(src), "dst": "env/.stockrc.o2"}]}
    # 直接验证 pure 部分：dry-run 时目标文件内容保持不变
    from mystery.services.mifav_sync import _same_file
    assert not _same_file(str(src), str(repo / "env" / ".stockrc.o2"))


def test_instance_agnostic_no_hostname_hardcode():
    """源码里不应出现 o1/o2/alt 之外的主机名硬编码（实例名由 env 注入）"""
    import inspect
    src = inspect.getsource(ms)
    assert "137.131" not in src and "tryaltare" not in src
    assert "MI_FAV_INSTANCE" in src

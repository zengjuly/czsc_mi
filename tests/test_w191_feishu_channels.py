"""W191：三类飞书通知走独立机器人（macd / watch / scan）。

覆盖：默认 URL 三者互不相同、环境变量/文件覆盖优先级、未知渠道回退通用、
send_text 真正打到渠道 URL，以及三个调用方与两个脚本的源码级断言。
"""
from pathlib import Path as RealPath
from unittest.mock import MagicMock, patch

from mystery.services import feishu as m

HOOK_MACD = "86b27f77-20b6-4706-ae48-a97ecd7d5901"
HOOK_WATCH = "1a921454-1b90-477b-974e-77db484cea0e"
HOOK_SCAN = "63b6ae47-72ca-4f08-9d4c-6c40e0260a0f"
CHANNEL_ENVS = ("FEISHU_WEBHOOK_MACD", "FEISHU_WEBHOOK_WATCH",
                "FEISHU_WEBHOOK_SCAN")


class _NoFileHome:
    """让渠道专属配置文件不存在，专测内置默认 URL。"""

    @staticmethod
    def home():
        return RealPath("/nonexistent/w191")


def _clear_env(monkeypatch):
    for name in CHANNEL_ENVS + ("FEISHU_WEBHOOK",):
        monkeypatch.delenv(name, raising=False)


def test_channel_defaults_are_three_distinct_bots(monkeypatch):
    _clear_env(monkeypatch)
    monkeypatch.setattr(m, "Path", _NoFileHome)
    urls = {c: m.channel_webhook_url(c) for c in ("macd", "watch", "scan")}
    assert HOOK_MACD in urls["macd"]
    assert HOOK_WATCH in urls["watch"]
    assert HOOK_SCAN in urls["scan"]
    assert len(set(urls.values())) == 3, "三类通知必须打到三个不同机器人"


def test_channel_env_override(monkeypatch):
    _clear_env(monkeypatch)
    monkeypatch.setattr(m, "Path", _NoFileHome)
    monkeypatch.setenv("FEISHU_WEBHOOK_MACD", "https://x/macd-custom")
    assert m.channel_webhook_url("macd") == "https://x/macd-custom"
    # 只覆盖 macd，其他渠道仍走各自默认
    assert HOOK_SCAN in m.channel_webhook_url("scan")


def test_channel_file_override(monkeypatch, tmp_path):
    _clear_env(monkeypatch)
    d = tmp_path / ".config" / "czsc_mi"
    d.mkdir(parents=True)
    (d / "feishu_webhook_watch").write_text("https://x/watch-file\n",
                                            encoding="utf-8")
    monkeypatch.setattr(m.Path, "home", lambda: tmp_path)
    assert m.channel_webhook_url("watch") == "https://x/watch-file"


def test_env_beats_file(monkeypatch, tmp_path):
    _clear_env(monkeypatch)
    d = tmp_path / ".config" / "czsc_mi"
    d.mkdir(parents=True)
    (d / "feishu_webhook_scan").write_text("https://x/scan-file",
                                           encoding="utf-8")
    monkeypatch.setattr(m.Path, "home", lambda: tmp_path)
    monkeypatch.setenv("FEISHU_WEBHOOK_SCAN", "https://x/scan-env")
    assert m.channel_webhook_url("scan") == "https://x/scan-env"


def test_unknown_channel_falls_back_to_generic(monkeypatch):
    _clear_env(monkeypatch)
    monkeypatch.setenv("FEISHU_WEBHOOK", "https://x/generic")
    assert m.channel_webhook_url("unknown") == "https://x/generic"


def test_send_text_uses_channel_webhook(monkeypatch):
    monkeypatch.setattr(m, "channel_webhook_url", lambda c: "https://x/scan")
    resp = MagicMock()
    resp.__enter__ = lambda s: s
    resp.__exit__ = lambda s, *a: False
    resp.read = lambda: b'{"code":0}'
    with patch.object(m.urllib.request, "urlopen", return_value=resp) as u:
        assert m.send_text("扫描完成", channel="scan") is True
    assert u.call_args[0][0].full_url == "https://x/scan"


def test_three_callers_use_their_channel():
    """源码级断言：三类通知各走各的机器人，互不串群。"""
    import mystery.services.minute_macd as mm
    import mystery.services.scan_notify as sn
    import mystery.services.watch_service as ws
    assert 'channel="macd"' in RealPath(mm.__file__).read_text(encoding="utf-8")
    assert 'channel="watch"' in RealPath(ws.__file__).read_text(encoding="utf-8")
    assert 'channel="scan"' in RealPath(sn.__file__).read_text(encoding="utf-8")


def test_scripts_use_scan_channel():
    root = RealPath(__file__).resolve().parents[1]
    src = (root / "scripts" / "feishu_notify.py").read_text(encoding="utf-8")
    assert 'channel_webhook_url("scan")' in src
    sh = (root / "scripts" / "daily_report.sh").read_text(encoding="utf-8")
    assert HOOK_SCAN in sh

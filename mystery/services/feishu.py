"""mystery.services.feishu — 统一的飞书通知出口（纯标准库，零外部依赖）。

设计：
- 走飞书群机器人 webhook（urllib + json），不依赖 Hermes / gateway / 任何第三方库；
- 通用 webhook 来源优先级：环境变量 FEISHU_WEBHOOK > ~/.config/czsc_mi/feishu_webhook；
- W191：三类通知改走各自独立的飞书机器人（channel），互不串群：
    * macd  —— 盘中 MACD 变更
    * watch —— 定制观测条件成立
    * scan  —— 后台扫描完成 / Mistery 趋势交易日报
  渠道 webhook 来源优先级：渠道专属环境变量 > 渠道专属配置文件 >
  内置默认 URL > 通用 webhook（未知渠道回退通用，保持旧调用可用）。
- 发送成功判据兼容飞书两种返回（"Success" 或 "code":0）。

这样 czsc_mi 的通知链路收敛为「Python 标准库 + 飞书 webhook」一条，
O2 等内存受限节点无需再安装/维护 Hermes（省几百 MB + 独立 venv）。
"""
from __future__ import annotations

import json
import logging
import os
import socket
import urllib.request
from pathlib import Path
from typing import Optional

logger = logging.getLogger(__name__)

_WEBHOOK_FILE = Path.home() / ".config" / "czsc_mi" / "feishu_webhook"

# W191：三类通知独立机器人。channel -> (内置默认 URL, 环境变量名, 配置文件相对 ~/.config)
# 内置默认 URL 让各机开箱即用；环境变量/文件覆盖便于改机器人而不动代码。
_CHANNELS = {
    "macd": (
        "https://open.feishu.cn/open-apis/bot/v2/hook/86b27f77-20b6-4706-ae48-a97ecd7d5901",
        "FEISHU_WEBHOOK_MACD",
        ".config/czsc_mi/feishu_webhook_macd",
    ),
    "watch": (
        "https://open.feishu.cn/open-apis/bot/v2/hook/1a921454-1b90-477b-974e-77db484cea0e",
        "FEISHU_WEBHOOK_WATCH",
        ".config/czsc_mi/feishu_webhook_watch",
    ),
    "scan": (
        "https://open.feishu.cn/open-apis/bot/v2/hook/63b6ae47-72ca-4f08-9d4c-6c40e0260a0f",
        "FEISHU_WEBHOOK_SCAN",
        ".config/czsc_mi/feishu_webhook_scan",
    ),
}


def server_name() -> str:
    """飞书通知里的服务器标识：环境变量 MYSTERY_SERVER_NAME 优先，
    其次 hostname。用于多机部署时区分通知来自哪台（O1/O2/ZZ/ALT/O3）。"""
    return (os.environ.get("MYSTERY_SERVER_NAME", "").strip()
            or socket.gethostname())


def webhook_url() -> str:
    """获取通用飞书 webhook：环境变量优先，其次配置文件。"""
    url = os.environ.get("FEISHU_WEBHOOK", "").strip()
    if url:
        return url
    try:
        if _WEBHOOK_FILE.exists():
            return _WEBHOOK_FILE.read_text(encoding="utf-8").strip()
    except Exception as e:  # pragma: no cover - 文件异常极罕见
        logger.warning(f"[feishu] 读取 webhook 配置失败: {str(e)[:80]}")
    return ""


def channel_webhook_url(channel: str) -> str:
    """按渠道取 webhook（W191）。

    优先级：渠道专属环境变量 > 渠道专属配置文件 > 内置默认 URL > 通用 webhook。
    未知渠道无专属配置时回退通用 webhook，保持旧调用方可用。
    """
    spec = _CHANNELS.get(channel or "")
    if spec is None:
        return webhook_url()
    default_url, env_name, file_rel = spec
    url = os.environ.get(env_name, "").strip()
    if url:
        return url
    try:
        p = Path.home() / file_rel
        if p.exists():
            url = p.read_text(encoding="utf-8").strip()
            if url:
                return url
    except Exception as e:  # pragma: no cover - 文件异常极罕见
        logger.warning(f"[feishu] 读取 {channel} webhook 配置失败: {str(e)[:80]}")
    if default_url:
        return default_url
    return webhook_url()


def send_text(text: str, *, prefix: str = "", channel: str = "") -> bool:
    """发送纯文本消息到飞书 webhook。返回是否成功。

    ``channel`` 为空走通用 webhook（向后兼容）；传入 macd/watch/scan 时走
    W191 独立机器人。
    """
    if not text:
        return False
    url = channel_webhook_url(channel) if channel else webhook_url()
    if not url:
        logger.warning(
            "[feishu] 未配置飞书 webhook（FEISHU_WEBHOOK 或 ~/.config/czsc_mi/feishu_webhook），跳过发送")
        return False
    # W139：所有飞书通知统一带服务器标识，便于多机部署区分来源。
    tag = f"【{server_name()}】"
    body_text = f"{tag}{prefix}{text}" if prefix else f"{tag}{text}"
    payload = json.dumps(
        {"msg_type": "text", "content": {"text": body_text}},
        ensure_ascii=False,
    ).encode("utf-8")
    req = urllib.request.Request(
        url, data=payload, headers={"Content-Type": "application/json"})
    try:
        with urllib.request.urlopen(req, timeout=15) as resp:
            body = resp.read().decode("utf-8", errors="replace")
        ok = "Success" in body or '"code":0' in body or '"code": 0' in body
        logger.info(f"[feishu] send channel={channel or 'default'} ok={ok} resp={body[:120]}")
        return ok
    except Exception as e:
        logger.warning(f"[feishu] send 失败: {str(e)[:120]}")
        return False


__all__ = ["webhook_url", "channel_webhook_url", "server_name", "send_text"]

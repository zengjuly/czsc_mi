"""mystery.services.feishu_file — 飞书「自建应用」文件/文本发送（纯标准库）。

背景
----
群自定义机器人 webhook（~/.config/czsc_mi/feishu_webhook）只能发 text/post/
image/card，**不支持 file 消息**。要把 Excel 作为「文档」直接发到群里，必须
用飞书自建应用：app_id/app_secret 换 tenant_access_token → 上传文件拿 file_key
→ 以应用身份把 file 消息发到 chat_id。

设计
----
- 零第三方依赖：urllib + 手写 multipart/form-data，无需 lark-oapi。
- 凭证来源（按优先级）：
    1) 环境变量 FEISHU_APP_ID / FEISHU_APP_SECRET / FEISHU_CHAT_ID
    2) 配置文件 ~/.config/czsc_mi/feishu_app.json
       {"app_id": "cli_xxx", "app_secret": "xxx", "chat_id": "oc_xxx"}
- 凭证缺失 → 所有发送函数返回 False + 明确日志，**不影响主流程**（后台扫描 /
  日报照常完成）。文本消息仍可由调用方走现有 webhook 兜底。
- tenant_access_token 进程内缓存（提前 5 分钟过期），避免每条消息都换 token。

此模块只负责「飞书 API 交互」，不含业务拼装；纯函数部分可离线单测。
"""
from __future__ import annotations

import json
import logging
import os
import time
import urllib.error
import urllib.parse
import urllib.request
from pathlib import Path
from typing import Dict, Optional, Tuple

logger = logging.getLogger(__name__)

_APP_FILE = Path.home() / ".config" / "czsc_mi" / "feishu_app.json"

_TOKEN_URL = "https://open.feishu.cn/open-apis/auth/v3/tenant_access_token/internal"
_UPLOAD_URL = "https://open.feishu.cn/open-apis/im/v1/files"
_SEND_URL = "https://open.feishu.cn/open-apis/im/v1/messages"

_token_cache: Dict[str, object] = {"token": "", "expire_at": 0.0}


# ---------------- 凭证 ----------------

def app_credentials(*, app_file: Optional[Path] = None) -> Dict[str, str]:
    """读取飞书自建应用凭证：环境变量优先，其次配置文件。

    返回 {"app_id","app_secret","chat_id"}（缺省为空串）。纯函数式：
    ``app_file`` 可注入便于单测。
    """
    path = Path(app_file) if app_file is not None else _APP_FILE
    cfg: Dict[str, str] = {"app_id": "", "app_secret": "", "chat_id": ""}
    try:
        if path.exists():
            data = json.loads(path.read_text(encoding="utf-8"))
            if isinstance(data, dict):
                for k in cfg:
                    cfg[k] = str(data.get(k, "") or "").strip()
    except Exception as e:  # pragma: no cover - 文件异常极罕见
        logger.warning("[feishu_file] 读取凭证文件失败: %s", str(e)[:100])
    for k in cfg:
        env = os.environ.get("FEISHU_" + k.upper(), "").strip()
        if env:
            cfg[k] = env
    return cfg


def credentials_ready(*, app_file: Optional[Path] = None) -> bool:
    """是否具备发文件所需全套凭证（用于降级判断 / 自检）。"""
    c = app_credentials(app_file=app_file)
    return bool(c["app_id"] and c["app_secret"] and c["chat_id"])


# ---------------- token ----------------

def _http_json(url: str, payload: bytes, headers: Dict[str, str],
               timeout: int = 20) -> Tuple[int, dict]:
    req = urllib.request.Request(url, data=payload, headers=headers, method="POST")
    try:
        with urllib.request.urlopen(req, timeout=timeout) as resp:
            raw = resp.read().decode("utf-8", "replace")
        try:
            return resp.status, json.loads(raw)
        except ValueError:
            return resp.status, {"raw": raw[:400]}
    except urllib.error.HTTPError as e:
        raw = e.read().decode("utf-8", "replace")
        try:
            return e.code, json.loads(raw)
        except ValueError:
            return e.code, {"raw": raw[:400]}
    except urllib.error.URLError as e:
        return -1, {"error": str(getattr(e, "reason", e))[:200]}


def tenant_access_token(*, force: bool = False,
                        app_file: Optional[Path] = None) -> str:
    """获取 tenant_access_token（进程内缓存，提前 5 分钟过期）。"""
    now = time.time()
    if (not force and _token_cache["token"]
            and float(_token_cache["expire_at"]) - 300 > now):
        return str(_token_cache["token"])
    c = app_credentials(app_file=app_file)
    if not (c["app_id"] and c["app_secret"]):
        logger.warning("[feishu_file] 未配置 FEISHU_APP_ID/FEISHU_APP_SECRET"
                       " 或 feishu_app.json，无法获取 token")
        return ""
    payload = json.dumps({"app_id": c["app_id"], "app_secret": c["app_secret"]}).encode("utf-8")
    _, data = _http_json(_TOKEN_URL, payload, {"Content-Type": "application/json"})
    if data.get("code") == 0 and data.get("tenant_access_token"):
        _token_cache["token"] = data["tenant_access_token"]
        _token_cache["expire_at"] = now + int(data.get("expire", 7200))
        return str(data["tenant_access_token"])
    logger.warning("[feishu_file] 获取 tenant_access_token 失败: %s", str(data)[:200])
    return ""


# ---------------- 文件上传 ----------------

def _multipart(boundary: str, file_path: Path) -> bytes:
    """手写 multipart/form-data：file_type=stream + 文件二进制。"""
    name = file_path.name
    head = (
        f"--{boundary}\r\n"
        'Content-Disposition: form-data; name="file_type"\r\n\r\n'
        "stream\r\n"
        f"--{boundary}\r\n"
        f'Content-Disposition: form-data; name="file"; filename="{name}"\r\n'
        "Content-Type: application/octet-stream\r\n\r\n"
    ).encode("utf-8")
    tail = f"\r\n--{boundary}--\r\n".encode("utf-8")
    return head + file_path.read_bytes() + tail


def upload_file(file_path: str, *, app_file: Optional[Path] = None) -> str:
    """上传本地文件到飞书，返回 file_key；失败返回空串。"""
    p = Path(file_path)
    if not p.is_file():
        logger.warning("[feishu_file] 文件不存在: %s", file_path)
        return ""
    token = tenant_access_token(app_file=app_file)
    if not token:
        return ""
    boundary = "----czscmiBoundary7d1f3a"
    body = _multipart(boundary, p)
    url = _UPLOAD_URL + "?file_type=stream"
    _, data = _http_json(
        url, body,
        {"Authorization": "Bearer " + token,
         "Content-Type": "multipart/form-data; boundary=" + boundary},
        timeout=60,
    )
    key = ""
    if data.get("code") == 0:
        key = str((data.get("data") or {}).get("file_key", "") or "")
    if not key:
        logger.warning("[feishu_file] 上传文件失败: %s", str(data)[:200])
    return key


# ---------------- 发送消息 ----------------

def _send_payload(receive_id: str, msg_type: str, content: dict, *,
                  token: str, app_file: Optional[Path] = None) -> bool:
    body = json.dumps(
        {"receive_id": receive_id, "msg_type": msg_type,
         "content": json.dumps(content, ensure_ascii=False)},
        ensure_ascii=False,
    ).encode("utf-8")
    url = _SEND_URL + "?receive_id_type=" + urllib.parse.quote("chat_id")
    _, data = _http_json(
        url, body,
        {"Authorization": "Bearer " + token, "Content-Type": "application/json"},
    )
    ok = data.get("code") == 0
    if not ok:
        logger.warning("[feishu_file] 发送消息失败(%s): %s", msg_type, str(data)[:200])
    return ok


def send_file(file_path: str, *, app_file: Optional[Path] = None) -> bool:
    """把本地文件作为飞书「文件消息」发到配置群。凭证缺失返回 False。

    这是用户要的「直接发送文档」：群里出现可点开/下载的 Excel 卡片。
    """
    c = app_credentials(app_file=app_file)
    if not (c["app_id"] and c["app_secret"] and c["chat_id"]):
        logger.warning("[feishu_file] 未配置飞书自建应用凭证"
                       "（FEISHU_APP_ID/SECRET/CHAT_ID 或 feishu_app.json），"
                       "跳过文件发送；Excel 仍在本地 output 目录")
        return False
    key = upload_file(file_path, app_file=app_file)
    if not key:
        return False
    token = tenant_access_token(app_file=app_file)
    return _send_payload(c["chat_id"], "file", {"file_key": key}, token=token,
                         app_file=app_file)


def send_text(text: str, *, app_file: Optional[Path] = None) -> bool:
    """用应用身份发文本（可选；webhook 不可用时兜底）。凭证缺失返回 False。"""
    if not text:
        return False
    c = app_credentials(app_file=app_file)
    if not (c["app_id"] and c["app_secret"] and c["chat_id"]):
        return False
    token = tenant_access_token(app_file=app_file)
    if not token:
        return False
    return _send_payload(c["chat_id"], "text", {"text": text}, token=token,
                         app_file=app_file)


__all__ = [
    "app_credentials", "credentials_ready", "tenant_access_token",
    "upload_file", "send_file", "send_text",
]

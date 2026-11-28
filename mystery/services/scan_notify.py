"""mystery.services.scan_notify — 扫描/日报结果的飞书通知统一编排（W122）。

职责
----
把「扫描任务详情页链接 + Excel 报告下载直链」接进飞书通知，覆盖两个触发点：
  1) Web 后台扫描完成（CLI ``scan --bg-task-id`` 的 done 分支）
  2) 每日日报（scripts/feishu_notify.py 成功消息）

发送策略（W122：由「飞书 app 发文件」改为「O2 静态直链」）
----------------------------------------------------------
- **文本 + 详情链接 + Excel 直链**：全部走现有群 webhook（``services.feishu.send_text``），
  零飞书 app 凭证即可用，链接即点即开/即下。
- **Excel 直链**：O2 nginx 的 ``/reports/`` location 直接 alias 到 output 目录，
  URL 形态 ``<web_base>/reports/<quote(文件名)>``。不再依赖自建应用上传文件——
  飞书群 webhook 本就不支持发文件，之前的 app 凭证方案需额外配置且三机都没有。

本模块只做纯拼装 + URL 封装，文件名查找/URL 生成均为纯函数，便于离线单测。
"""
from __future__ import annotations

import glob
import logging
import os
from pathlib import Path
from typing import Optional
from urllib.parse import quote

logger = logging.getLogger(__name__)

DEFAULT_BASE_URL = "https://o2.zzhappyxiaowu.dpdns.org:18601/"
REPORTS_PATH = "/reports/"


def web_base_url() -> str:
    """Web 对外 base URL：环境变量优先（与 W90 stock_detail_url 同口径）。"""
    return (os.environ.get("MYSTERY_WEB_BASE_URL", "").strip() or DEFAULT_BASE_URL).rstrip("/")


def detail_url(job_id: int, *, sig_key: str = "") -> str:
    """构造扫描任务详情页完整 URL（含跨标签鉴权 token）。

    与 W119 ``job_detail_url`` 完全同构（``?scan_job=ID&sig=..&at=..``），但
    内联拼装、不 import streamlit 视图模块——这样日报脚本（纯标准库）也能用。
    token 由 ``auth.make_auth_token()`` 生成（轻量、纯标准库）；未启用鉴权时
    无 at 参数，链接仍可用。
    """
    from ..apps.web.auth import make_auth_token
    tok = make_auth_token() or ""
    q = f"scan_job={int(job_id)}"
    if sig_key:
        q += f"&sig={quote(sig_key, safe='')}"
    if tok:
        q += f"&at={quote(tok, safe='')}"
    return f"{web_base_url()}/?{q}"


def report_url(file_path: str, *, base_url: str = "") -> str:
    """把 output 目录下的 Excel 路径转成 O2 静态下载直链。

    ``/home/ubuntu/stock/output/扫描报告_job42_20261122.xlsx`` →
    ``https://o2.zzhappyxiaowu.dpdns.org:18601/reports/扫描报告_job42_20261122.xlsx``
    中文文件名按 UTF-8 做 percent-encode（nginx alias 已按 UTF-8 解码）。
    空路径返回空串。
    """
    if not file_path:
        return ""
    name = os.path.basename(str(file_path))
    if not name:
        return ""
    base = (base_url or web_base_url()).rstrip("/")
    return f"{base}{REPORTS_PATH}{quote(name, safe='')}"


def find_job_excel(job_id: int, *, report_dir: str = "") -> str:
    """按 W98 命名约定找 job 的 Excel（扫描报告_job{ID}_*.xlsx），取最新一份。

    纯查找函数（可注入 report_dir 便于单测）；找不到返回空串。
    """
    if not job_id:
        return ""
    try:
        d = report_dir or _output_dir()
        hits = glob.glob(os.path.join(d, f"扫描报告_job{int(job_id)}_*.xlsx"))
        return max(hits, key=os.path.getmtime) if hits else ""
    except Exception as e:  # pragma: no cover
        logger.warning("[scan_notify] 查找 job Excel 失败: %s", str(e)[:100])
        return ""


def find_latest_daily_excel(*, report_dir: str = "") -> str:
    """找最新正式日报 Excel（每日股票分析报告_*.xlsx，排除回放），取 mtime 最新。"""
    try:
        d = report_dir or _output_dir()
        hits = [p for p in glob.glob(os.path.join(d, "每日股票分析报告_*.xlsx"))
                if "回放" not in os.path.basename(p)]
        return max(hits, key=os.path.getmtime) if hits else ""
    except Exception as e:  # pragma: no cover
        logger.warning("[scan_notify] 查找日报 Excel 失败: %s", str(e)[:100])
        return ""


def _output_dir() -> str:
    from ..config import output_dir
    return output_dir()


def compose_text(title: str, job_id: int, *, n_ok: Optional[int] = None,
                 n_fail: Optional[int] = None, extra_lines: Optional[list] = None,
                 report_link: str = "") -> str:
    """拼装通知正文（纯函数）。含详情链接；有报告直链则附下载行。"""
    lines = [title] + ([f"任务 #{job_id}"] if job_id else [])
    if n_ok is not None or n_fail is not None:
        lines.append(f"扫描成功 {n_ok if n_ok is not None else '—'} 只"
                     f"（失败 {n_fail if n_fail is not None else '—'}）")
    for ln in (extra_lines or []):
        if ln:
            lines.append(str(ln))
    try:
        if job_id:
            lines.append(f"🔗 报告详情：{detail_url(job_id)}")
        else:
            lines.append(f"🔗 扫描记录：{web_base_url()}/")
    except Exception as e:  # 详情链接生成失败不影响通知主体
        logger.warning("[scan_notify] 详情链接生成失败: %s", str(e)[:100])
    if report_link:
        lines.append(f"📥 Excel 报告下载：{report_link}")
    return "\n".join(lines)


def notify_scan_result(job_id: int, *, title: str, n_ok: Optional[int] = None,
                       n_fail: Optional[int] = None, extra_lines: Optional[list] = None,
                       report_dir: str = "") -> dict:
    """统一发送入口：webhook 文本（详情链接 + Excel 直链）。

    返回 {"text_ok": bool, "report_url": str, "excel": str}。任何异常都被吞掉，
    保证通知失败绝不拖垮扫描 / 日报主流程。
    """
    from . import feishu as _feishu

    # W128: 自选扫描不写 scan_jobs（job_id 为空），回退找最新日报 Excel
    excel = find_job_excel(job_id, report_dir=report_dir) if job_id else ""
    if not excel:
        excel = find_latest_daily_excel(report_dir=report_dir)
    link = report_url(excel)
    text = compose_text(title, job_id, n_ok=n_ok, n_fail=n_fail,
                        extra_lines=extra_lines, report_link=link)
    text_ok = False
    try:
        # W191：后台扫描完成 / 日报走 scan 独立机器人（与 MACD、观测条件分群）
        text_ok = _feishu.send_text(text, channel="scan")
    except Exception as e:  # pragma: no cover
        logger.warning("[scan_notify] 发送文本通知失败: %s", str(e)[:120])
    return {"text_ok": text_ok, "report_url": link, "excel": excel}


__all__ = [
    "web_base_url", "detail_url", "report_url", "find_job_excel",
    "find_latest_daily_excel", "compose_text", "notify_scan_result",
]

#!/usr/bin/env python
"""scripts/feishu_notify.py — 从 DB 提取最新扫描摘要并发送飞书（纯标准库，无 LLM）。

用法:
  python feishu_notify.py                 # 成功消息（读最新 scan_job + Top N + 真三振）
  python feishu_notify.py --error "..."   # 失败告警（附 pipeline 错误片段）

webhook 来源（W191：扫描/日报走 scan 独立机器人，按优先级）:
  1. 环境变量 FEISHU_WEBHOOK_SCAN
  2. 文件 ~/.config/czsc_mi/feishu_webhook_scan（一行 URL）
  3. mystery.services.feishu 内置的 scan 机器人默认 URL
  4. 通用 FEISHU_WEBHOOK / ~/.config/czsc_mi/feishu_webhook（回退）
未配置 → 打印"未配置飞书 webhook，跳过发送"，exit 0（不阻塞定时任务）。

环境: MYSTERY_DB_PATH / MYSTERY_REPORT_DIR（可缺省，用默认路径）。
"""
from __future__ import annotations

import argparse
import json
import os
import socket
import sqlite3
import sys
import urllib.request
from datetime import datetime
from pathlib import Path

# W191：复用 mystery.services.feishu 的渠道 webhook 解析（scan 独立机器人）
sys.path.insert(0, str(Path(__file__).resolve().parents[1]))

# 从脚本位置推导 stock/data/db（scripts/ 的上级是仓库根，再上级是 stock）
_STOCK_DIR = Path(__file__).resolve().parents[2]
_DEFAULT_DB = os.fspath(_STOCK_DIR / "data/db/mystery_cache.db")
_WEBHOOK_FILE = Path.home() / ".config" / "czsc_mi" / "feishu_webhook"


def _server_name() -> str:
    """W139：通知里的服务器标识（MYSTERY_SERVER_NAME > hostname）。"""
    return (os.environ.get("MYSTERY_SERVER_NAME", "").strip()
            or socket.gethostname())


def _webhook() -> str:
    """W191：扫描/日报走 scan 独立机器人；复用统一出口的渠道解析，含回退。"""
    try:
        from mystery.services.feishu import channel_webhook_url
        return channel_webhook_url("scan")
    except Exception:
        pass
    # 回退（feishu 模块不可用时）：scan 专属 env/文件 > 通用
    url = os.environ.get("FEISHU_WEBHOOK_SCAN", "").strip()
    if url:
        return url
    try:
        scan_file = Path.home() / ".config" / "czsc_mi" / "feishu_webhook_scan"
        if scan_file.exists():
            url = scan_file.read_text(encoding="utf-8").strip()
            if url:
                return url
    except Exception:
        pass
    url = os.environ.get("FEISHU_WEBHOOK", "").strip()
    if url:
        return url
    try:
        if _WEBHOOK_FILE.exists():
            return _WEBHOOK_FILE.read_text(encoding="utf-8").strip()
    except Exception:
        pass
    return ""


def _db_path() -> str:
    return os.environ.get("MYSTERY_DB_PATH", "").strip() or _DEFAULT_DB


def _report_dir() -> str:
    d = os.environ.get("MYSTERY_REPORT_DIR", "").strip()
    if d:
        return d
    # 回退：czsc_mi/output（与 config.output_dir 默认一致）
    return str(Path(__file__).resolve().parents[1] / "output")


def _build_ok_message() -> str:
    db = _db_path()
    conn = sqlite3.connect(db)
    try:
        # W41：优先取当日 watchlist job（18:00 管线产物），其次任意最新 job。
        # 旧实现 ORDER BY id DESC LIMIT 1 不分类型：先跑全市场再跑自选会让
        # Top8 变成 86 只自选（或反之）。
        job = conn.execute(
            "SELECT id, trade_date, started_at, n_ok, n_fail "
            "FROM scan_jobs WHERE scan_type='watchlist' "
            "AND trade_date=date('now','localtime') "
            "ORDER BY id DESC LIMIT 1").fetchone()
        if not job:
            job = conn.execute(
                "SELECT id, trade_date, started_at, n_ok, n_fail "
                "FROM scan_jobs ORDER BY id DESC LIMIT 1").fetchone()
        if not job:
            return "⚠️ 定时任务完成，但库中无 scan_jobs 记录（扫描未写库？）"
        job_id, trade_date, started_at, n_ok, n_fail = job
        rows = conn.execute(
            "SELECT symbol, score, true_resonance, payload_json "
            "FROM scan_results WHERE job_id=? ORDER BY "
            "COALESCE(score, -1) DESC LIMIT 8", (job_id,)).fetchall()
        tr_rows = conn.execute(
            "SELECT symbol, score, payload_json FROM scan_results "
            "WHERE job_id=? AND true_resonance=1 ORDER BY COALESCE(score, -1) DESC",
            (job_id,)).fetchall()
    finally:
        conn.close()

    def _name(payload_json: str) -> str:
        try:
            return str(json.loads(payload_json).get("name") or "")
        except Exception:
            return ""

    lines = [f"📊 Mistery 趋势交易日报 {trade_date or ''}",
             f"✅ 扫描 {n_ok} 只（失败 {n_fail}）"]

    # W37 大盘滤网（W40 接入飞书）：复用 market_env_summary/market_env_line
    # 单一实现，走 fetch_index 归一通道；失败跳过，不阻塞发送。
    try:
        sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
        from mystery.adapters.market import MarketDataClient
        from mystery.services.analyze import (market_env_line,
                                              market_env_summary)
        lines.append(market_env_line(market_env_summary(MarketDataClient())))
    except Exception as e:
        print(f"[feishu_notify] 大盘滤网跳过: {e}")
    if rows:
        lines.append("🏆 评分 Top 8：")
        for i, (sym, score, _tr, payload) in enumerate(rows, 1):
            nm = _name(payload)
            lines.append(f"  {i}. {sym} {nm} 分={score}")
    if tr_rows:
        lines.append(f"🔔 真三振 {len(tr_rows)} 只：")
        for sym, score, payload in tr_rows:
            nm = _name(payload)
            lines.append(f"  · {sym} {nm} 分={score}")

    # W27b（008.md P3）：管线 2/3 步失败可观测——附当日状态行（若存在）
    try:
        import datetime as _dt
        sp = Path(_report_dir()) / 'pipeline_status.json'
        if sp.exists():
            st = json.loads(sp.read_text(encoding='utf-8'))
            if st.get('date') == _dt.date.today().isoformat():
                _steps = (('板块K线', st.get('sector_kline_sync')),
                          ('股本', st.get('shares_refresh')),
                          ('换手', st.get('turnover_derive')))
                _bad = [n for n, v in _steps if v != 'ok']
                if _bad:
                    lines.append("🧾 ⚠️DEGRADED 管线降级："
                                 + "、".join(_bad) + " 未成功（信号慎用）")
                else:
                    lines.append("🧾 管线状态：全部 ok")
    except Exception:
        pass

    # W122：扫描任务详情链接 + O2 静态直链下载（不再依赖飞书 app 凭证 / 已失效的 GitHub raw）。
    try:
        sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
        from mystery.services.scan_notify import (
            detail_url, find_job_excel, find_latest_daily_excel, report_url)
        lines.append(f"🔗 报告详情: {detail_url(int(job_id))}")
        # W575：Excel 优先取「本次 job 的扫描报告」(扫描报告_jobN_*.xlsx)，
        # 找不到再回退最新日报。旧实现只找 find_latest_daily_excel（每日股票分析报告_*），
        # 该文件停在 12-04，导致日报附件一直是旧报告。
        daily = find_job_excel(int(job_id), report_dir=_report_dir())
        if not daily:
            daily = find_latest_daily_excel(report_dir=_report_dir())
        link = report_url(daily)
        if link:
            lines.append(f"📥 Excel 报告下载: {link}")
    except Exception as e:
        print(f"[feishu_notify] 详情/下载链接跳过: {str(e)[:100]}")
    return "\n".join(lines)


def _send(text: str) -> bool:
    url = _webhook()
    if not url:
        print("未配置 scan 飞书 webhook（FEISHU_WEBHOOK_SCAN 或 ~/.config/czsc_mi/feishu_webhook_scan），跳过发送")
        print("---- 消息预览 ----")
        print(f"【{_server_name()}】{text}")
        print("------------------")
        return False
    tagged = f"【{_server_name()}】{text}"
    payload = json.dumps({"msg_type": "text", "content": {"text": tagged}},
                          ensure_ascii=False).encode("utf-8")
    req = urllib.request.Request(url, data=payload,
                                 headers={"Content-Type": "application/json"})
    try:
        with urllib.request.urlopen(req, timeout=15) as resp:
            body = resp.read().decode("utf-8", errors="replace")
        ok = "Success" in body or '"code":0' in body
        print(f"飞书发送: {'✅' if ok else '❌'} {body[:200]}")
        return ok
    except Exception as e:
        print(f"飞书发送异常: {e}")
        return False


def main() -> int:
    ap = argparse.ArgumentParser()
    ap.add_argument("--error", default="", help="失败告警文案（否则发成功摘要）")
    args = ap.parse_args()

    # W41：显式配置了 MYSTERY_DB_PATH 但文件不存在 → 失败退出（旧行为：
    # sqlite3.connect 静默建空库 →「无 scan_jobs」还报成功）。
    env_db = os.environ.get("MYSTERY_DB_PATH", "").strip()
    if env_db and not Path(env_db).exists():
        print(f"❌ MYSTERY_DB_PATH 指向的库不存在: {env_db}")
        return 1

    if args.error:
        text = f"❌ Mistery 日报任务失败（{datetime.now():%Y-%m-%d %H:%M}）\n{args.error[:1500]}"
    else:
        text = _build_ok_message()
    # W41：发送失败必须非 0 退出——旧实现恒 return 0，cron 永远绿，
    # webhook 挂了都没人知道。未配置 webhook 仍按文档语义跳过（exit 0）。
    if not _webhook():
        print("未配置飞书 webhook，跳过发送（消息预览）：")
        print(text)
        return 0
    ok = _send(text)

    # W122：Excel 改为 O2 静态直链（已随正文消息一起发出），不再发飞书文件消息、
    # 不再需要自建应用凭证。保留此注释说明与 W121 方案的差异。

    return 0 if ok else 1


if __name__ == "__main__":
    sys.exit(main())

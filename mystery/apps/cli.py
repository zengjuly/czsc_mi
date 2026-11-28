#!/usr/bin/env python3
"""mystery.apps.cli — czsc-mi 命令入口（P3 收口 + 002.md W1-W2）。

用法：
  czsc-mi analyze --stock sh600519
  czsc-mi daily --watchlist --limit 3
  czsc-mi scan --limit 100 --signal true_resonance
  czsc-mi sync --period daily --period weekly --days 365
  czsc-mi sector-sync --sector ths_886015
  czsc-mi wave3 --watchlist --equity 1000000 --risk-pct 0.01
"""
from __future__ import annotations

import argparse
import json
import logging
import sys
import os
from datetime import datetime
from typing import Optional

from ..config import load_config, output_dir
from ..services.task_lock import TaskBusyError

logger = logging.getLogger(__name__)


def _ensure_default_ths_env() -> None:
    """未设置 THS_FUYAO_SCRIPT / THS_MARKETDB_DIR 时，从仓库 sibling 推导默认。

    czsc_mi 与 Financial-API 同级部署（../Financial-API）：默认
    fuyao.py 与 market.duckdb 路径。仅当环境变量未设且路径真实存在时
    注入（不存在则不设，交给降级链 tdx_api/tdx_local）。
    必须在 load_config() 展开 ${THS_...} 之前调用。
    """
    import os
    if os.environ.get("THS_FUYAO_SCRIPT") and os.environ.get("THS_MARKETDB_DIR"):
        return
    repo_root = os.path.dirname(os.path.dirname(os.path.dirname(
        os.path.abspath(__file__))))      # .../czsc_mi
    fa_root = os.path.join(os.path.dirname(repo_root), "Financial-API")
    if not os.path.isdir(fa_root):
        return
    if not os.environ.get("THS_FUYAO_SCRIPT"):
        cand = os.path.join(fa_root, "python", "toolkit", "fuyao", "scripts",
                            "fuyao.py")
        if os.path.isfile(cand):
            os.environ["THS_FUYAO_SCRIPT"] = cand
    if not os.environ.get("THS_MARKETDB_DIR"):
        cand = os.path.join(fa_root, "data")
        if os.path.isdir(cand):
            os.environ["THS_MARKETDB_DIR"] = cand


def _cmd_analyze(args: argparse.Namespace) -> int:
    """处理 `czsc-mi analyze`：单票深度分析，结果 JSON 输出到 stdout。return 0。"""
    from ..services.analyze import analyze_one_stock

    result = analyze_one_stock(args.stock, include_detail=not args.quick,
                               cfg=args.cfg)
    print(json.dumps(result.to_dict(), ensure_ascii=False))
    return 0


def _cmd_daily(args: argparse.Namespace) -> int:
    """处理 `czsc-mi daily`：对自选/指定标的并发分析，生成 Excel/HTML 日报（含换手 QA 行与大盘滤网），按分排序；无结果或失败返回 1。"""
    from ..apps.reports.excel_report import write_excel
    from ..apps.reports.html_report import write_html
    from ..services import watchlist as _wl
    from ..services.analyze import AnalysisService

    if args.watchlist:
        codes = _wl.load_watchlist()
    elif args.symbols:
        codes = list(args.symbols)
    else:
        codes = _wl.load_watchlist()
    if args.limit:
        codes = codes[:args.limit]
    if not codes:
        print("标的为空（--watchlist 读 data/watchlist.json，或用 --symbols 指定）")
        return 1
    results = []
    failed = 0
    from concurrent.futures import ThreadPoolExecutor, as_completed
    max_workers = max(1, int(getattr(args, 'workers', 4) or 4))

    # W13: 共享 AnalysisService 实例（模块级 analyze_one_stock 每只 new service，
    # 重复初始化 SQLite 连接/指数/日历缓存，4 线程实测慢 3 倍+，
    # 是 daily 86 只 6.5min 的根因之一；实例方法共享缓存且线程安全）
    svc = AnalysisService(args.cfg)

    def _one(code: str):
        """单只分析（线程内，共享 svc）：返回 (dict, None) 或 (None, 错误串)。"""
        try:
            # W186：批量路径与扫描链同口径放开财务补齐（PE/PB 等估值项
            # 库内缺失时在线补齐并回填，避免报告详情 PE/PB 长期为空）
            r = svc.analyze_one_stock(code, include_detail=True,
                                      fill_financial=True)
            return r.to_dict(), None
        except Exception as e:
            return None, f"{code} 分析失败跳过: {str(e)[:80]}"

    with ThreadPoolExecutor(max_workers=max_workers) as ex:
        futs = {ex.submit(_one, c): c for c in codes}
        for done_n, fut in enumerate(as_completed(futs), 1):
            d, err = fut.result()
            if err:
                failed += 1
                print(f"[daily] {err}", file=sys.stderr)
            elif d is not None and (args.min_score is None
                                    or (d.get('score') is not None
                                        and float(d['score']) >= args.min_score)):
                results.append(d)
            if done_n % 20 == 0 or done_n == len(codes):
                print(f"[daily] 进度 {done_n}/{len(codes)}（workers={max_workers}）",
                      flush=True)
    if not results:
        print("全部失败或低于最低分，未生成报告")
        return 1
    results.sort(key=lambda x: (x.get('score') is not None,
                                float(x.get('score') or -1)), reverse=True)
    out = output_dir(args.cfg)
    date_str = datetime.now().strftime("%Y%m%d")
    xlsx = f"{out}/每日股票分析报告_{date_str}.xlsx"
    html = f"{out}/每日股票分析报告_{date_str}.html"
    try:  # W26b QA 行（只读观测）
        from ..store.db import MysteryDB
        qa_line = _turnover_qa_line(
            MysteryDB(), results,
            (results[0].get('trade_date') or '')[:10] or date_str)
    except Exception:  # noqa: BLE001
        qa_line = ""
    # W37 大盘滤网（只读展示，现算不进个股缓存；会话缓存=每进程一次）
    try:
        from ..services.analyze import market_env_line, market_env_summary
        qa_line = (qa_line + "\n" if qa_line else "") + market_env_line(
            market_env_summary(svc.market))
    except Exception:  # noqa: BLE001
        pass
    # W84：各大指数研判（只读展示；会话级缓存，每日一次取数）
    major_indexes = None
    try:
        from ..services.index_analysis import analyze_major_indexes
        major_indexes = analyze_major_indexes(svc.market)
    except Exception:  # noqa: BLE001 指数分析失败不影响个股报告
        pass
    # W85：关注行业板块研判（真实板块指数 K 线 + 强相关个股；只读库）
    focus_sectors = None
    try:
        from ..services.sector_analysis import analyze_focus_sectors, sector_summary_line
        focus_sectors = analyze_focus_sectors(svc.market.db, results=results)
        if focus_sectors:
            qa_line = ((qa_line + "\n") if qa_line else "") + \
                sector_summary_line(focus_sectors)
    except Exception:  # noqa: BLE001 板块分析失败不影响个股报告
        pass
    # W94/B：日报同口径带「为什么没有三振」六门闩诊断。
    resonance_diag = None
    try:
        from ..apps.reports.resonance_diag import diagnose
        resonance_diag = diagnose(results, indexes=major_indexes or None)
    except Exception as e:  # noqa: BLE001 诊断表失败不影响日报主体
        print(f"[W94] 三振诊断跳过（不影响日报）: {str(e)[:100]}")
    write_excel(results, xlsx, qa_line=qa_line or None,
                major_indexes=major_indexes, focus_sectors=focus_sectors,
                resonance_diag=resonance_diag)
    write_html(results, html, qa_line=qa_line or None,
               major_indexes=major_indexes, focus_sectors=focus_sectors,
               resonance_diag=resonance_diag)
    print(f"共 {len(results)} 只（失败 {failed}）")
    print(xlsx)
    print(html)
    return 0


def _write_scan_report(results, args, job_id: int | None = None) -> None:
    """扫描结果生成 Excel/HTML 报告（扫描完成时同步落盘）。

    - 不传 job_id（默认，cron / 手动 --report / 回放）：文件名与 daily 一致
      （每日股票分析报告_YYYYMMDD.xlsx/.html），供飞书链接与 git push 复用；
      回放用 _回放_ 后缀 —— 均与原行为完全一致（零回归）。
    - 传 job_id（W98：Web 后台扫描 --report）：用「扫描报告_job{jid}_{date}」独立
      命名，绝不覆盖 cron 当日正式日报；Web 下载按文件名约定查找，不再等
      下载时回读完整 payload 现场补齐。

    W26b：附换手覆盖率 QA 行（只读观测，不改排序、不改 2%/低位门）。
    """
    from ..apps.reports.excel_report import index_payloads, write_excel
    from ..apps.reports.html_report import write_html
    from ..store.db import MysteryDB

    out = output_dir(args.cfg)
    date_str = datetime.now().strftime("%Y%m%d")
    # W94/D：回放报告独立命名（带 _回放_ + 回放日期），绝不覆盖当日正式日报，
    # 也不与飞书 xlsx 链接 / git push 的当日文件名冲突。
    as_of = (getattr(args, "as_of", None) or "").strip()[:10]
    if job_id:
        # W98：Web 后台扫描按 job 独立命名，不碰 cron 当日正式日报文件
        xlsx = f"{out}/扫描报告_job{job_id}_{date_str}.xlsx"
        html = f"{out}/扫描报告_job{job_id}_{date_str}.html"
    elif as_of:
        xlsx = f"{out}/每日股票分析报告_回放_{as_of.replace('-', '')}.xlsx"
        html = f"{out}/每日股票分析报告_回放_{as_of.replace('-', '')}.html"
    else:
        xlsx = f"{out}/每日股票分析报告_{date_str}.xlsx"
        html = f"{out}/每日股票分析报告_{date_str}.html"
    try:
        trade_date = (results[0].get('trade_date') or '')[:10] \
            if results else ''
        qa_line = _turnover_qa_line(MysteryDB(), results,
                                     trade_date or date_str) \
            if results else ""
    except Exception:  # noqa: BLE001 QA 失败不阻塞报告
        qa_line = ""
    # W37 大盘滤网（只读展示；新建 service 仅为取数通道，会话缓存一次）
    try:
        from ..services.analyze import (AnalysisService, market_env_line,
                                        market_env_summary)
        qa_line = (qa_line + "\n" if qa_line else "") + market_env_line(
            market_env_summary(AnalysisService(args.cfg).market))
    except Exception:  # noqa: BLE001
        pass
    # W84：全量后台扫描结果已含各大指数条目（is_index=True），抽离为独立区块，
    # 个股表只传股票结果，避免指数条目进入个股卡片/排序。
    # W92：指数行是 _index_result(d) 包装形态（研判字段在 index_analysis 子
    # 字典），必须解包成 analyze_major_indexes 裸 dict，否则「各大指数」工作表
    # / HTML 区块取不到 close/年线/形态等字段，整张表全是空值。
    # 自选/板块扫描的 results 不含指数行（W84 只在 market/full 并入），此时
    # 回退现算，保证日报始终有各大指数区块 —— 生产 11-10~11-13 四份日报只有
    # 「汇总报告 + 行业板块」却缺「各大指数」，根因就在这里（cron 走
    # scan --watchlist --report）。
    major_indexes = index_payloads(
        [r for r in results if r.get("is_index")])
    if not major_indexes:
        try:
            from ..services.analyze import AnalysisService
            from ..services.index_analysis import analyze_major_indexes
            major_indexes = analyze_major_indexes(
                AnalysisService(args.cfg).market) or []
        except Exception:  # noqa: BLE001 指数现算失败不阻塞日报主体
            major_indexes = []
    stock_results = [r for r in results if not r.get("is_index")]
    # W85：关注行业板块研判（真实板块指数 K 线；相关个股附带本期分析结论）
    focus_sectors = None
    try:
        from ..services.sector_analysis import analyze_focus_sectors, sector_summary_line
        focus_sectors = analyze_focus_sectors(MysteryDB(), results=stock_results)
        if focus_sectors:
            qa_line = ((qa_line + "\n") if qa_line else "") + \
                sector_summary_line(focus_sectors)
    except Exception:  # noqa: BLE001 板块分析失败不影响报告主体
        pass
    # W94/B：「为什么没有三振」六门闩诊断（只读 results，不取数不改判）。
    # 回放（--as-of）时在结论里标注历史截面，避免与实时结果混淆。
    resonance_diag = None
    try:
        from ..apps.reports.resonance_diag import diagnose
        resonance_diag = diagnose(stock_results, indexes=major_indexes or None,
                                  as_of=getattr(args, "as_of", "") or "")
    except Exception as e:  # noqa: BLE001 诊断表失败不影响日报主体
        print(f"[W94] 三振诊断跳过（不影响日报）: {str(e)[:100]}")
    write_excel(stock_results, xlsx, qa_line=qa_line or None,
                major_indexes=major_indexes or None,
                focus_sectors=focus_sectors,
                resonance_diag=resonance_diag)
    write_html(stock_results, html, qa_line=qa_line or None,
               major_indexes=major_indexes or None,
               focus_sectors=focus_sectors,
               resonance_diag=resonance_diag)
    print(f"报告已生成: {xlsx}")
    print(f"报告已生成: {html}")
    if resonance_diag:
        print(f"[三振诊断] {resonance_diag.get('conclusion', '')}")
    if qa_line:
        print(f"[换手QA] {qa_line}")
    if (rc := _suffix_orphans_hard_fail()):
        return rc
    return 0


def _suffix_orphans_hard_fail() -> int:
    """W48 收口：suffix_orphans 默认仅 QA WARN（不阻断 cron）。

    设环境变量 MYSTERY_SUFFIX_ORPHANS_FAIL=1 时升级为硬失败：库内仍存在
    suffix_orphans 孤儿行（W46 回潮）则返回退出码 4，供 daily_pipeline.sh /
    cron 据此告警。默认（未设开关）返回 0，不打断流程。
    """
    if not os.environ.get("MYSTERY_SUFFIX_ORPHANS_FAIL"):
        return 0
    try:
        from ..store.db import MysteryDB
        orphan = MysteryDB().data_fingerprint().get("suffix_orphans") or 0
    except Exception:  # noqa: BLE001 指纹读取失败不应阻断主流程
        return 0
    if orphan:
        print(f"ERROR: K线表存在 {orphan} 行 suffix_orphans 孤儿"
              f"（W46 回潮），MYSTERY_SUFFIX_ORPHANS_FAIL 已开启 → exit 4",
              file=sys.stderr)
        return 4
    return 0


def _print_db_fingerprint() -> None:
    """W31b（012.md）：scan/sync-turnover 启动先打一行数据指纹，
    防止忘 export MYSTERY_DB_PATH 打到仓内旧库还当成治理回退。"""
    try:
        from ..store.db import MysteryDB
        fp = MysteryDB().data_fingerprint()
        print(f"db={fp.get('db_path')} kline_max={fp.get('kline_max')}"
              f" as_of_max={fp.get('as_of_max')}"
              f" orphan={fp.get('suffix_orphans')}", flush=True)
    except Exception as e:  # noqa: BLE001 指纹失败不阻塞主流程
        print(f"[warn] db 指纹读取失败: {e}", file=sys.stderr)


def _cmd_scan(args: argparse.Namespace) -> int:
    """W88：带 ``--bg-task-id`` 时把进度/终态写 ``bg_task_log`` 台账。

    Web 后台按钮改为拉起独立 CLI 进程，页面只读台账渲染进度；CLI 自己负责
    心跳与终态，避免 Web 重启后 daemon 线程消失、台账永远停在 running。
    无该参数时行为与旧版完全一致（直接委托 body）。
    """
    tid = getattr(args, "bg_task_id", None)
    if not tid:
        return _cmd_scan_body(args)
    import time
    from ..services import bg_task_log as _btl

    db_path = _btl.db_path_of(getattr(args, "cfg", None))
    state = {"ts": 0.0, "done": -1}

    def _progress(done, total, stage="") -> None:
        # 与 components._bg_launch 同节流：5 秒或每 50 只写一次，短事务不拖慢扫描
        now = time.time()
        if now - state["ts"] >= 5.0 or done - state["done"] >= 50:
            state["ts"], state["done"] = now, done
            _btl.log_progress(db_path, tid, done, total, stage)

    _btl.log_progress(db_path, tid, 0, 0, "启动·独立扫描进程")
    holder: list = []
    nres: list = []
    try:
        rc = _cmd_scan_body(args, progress_cb=_progress,
                            job_holder=holder, result_holder=nres)
    except BaseException as e:  # noqa: BLE001 台账只记，不改变原有退出行为
        _btl.log_finish(db_path, tid, "error", error=str(e)[:300])
        raise
    job_id = holder[0] if holder else None
    _btl.log_finish(db_path, tid, "done",
                    job_id=job_id,
                    n_results=(nres[0] if nres else 0))
    # W128：后台扫描成功完成 → 同步 Excel 到 O2 + 飞书通知。
    # 分离部署后 CLI 跑在 O1，报表生成在 O1，但下载直链走 O2 的 /reports/，
    # 故先把 Excel scp 到 O2 output；自选扫描无 job_id 也要通知。
    # 通知/同步失败绝不影响扫描结果（内部吞异常，此处再包双保险）。
    if rc == 0:
        try:
            from ..services.scan_notify import (notify_scan_result,
                                                 find_job_excel,
                                                 find_latest_daily_excel)
            _kind = "全市场" if getattr(args, "market", False) else (
                "自选" if getattr(args, "watchlist", False) else "板块")
            # 找本次 Excel（有 job_id 找 job 报表，否则找最新日报）
            _excel = (find_job_excel(int(job_id)) if job_id else "") \
                or find_latest_daily_excel()
            # 同步到 O2（下载直链的真相源），失败仅告警不影响通知
            if _excel:
                try:
                    import subprocess as _sp
                    _o2 = "ubuntu@129.146.81.231:/home/ubuntu/stock/output/"
                    _key = os.path.expanduser("~/.ssh/id_ed25519_o2sync")
                    _sp.run(["scp", "-o", "StrictHostKeyChecking=no",
                             "-o", "ConnectTimeout=10", "-i", _key,
                             _excel, _o2], check=True, timeout=60,
                            stdout=_sp.DEVNULL, stderr=_sp.DEVNULL)
                    print(f"[W128] Excel 已同步 O2: {os.path.basename(_excel)}",
                          flush=True)
                except Exception as se:  # noqa: BLE001
                    print(f"[W128] Excel 同步 O2 失败(不影响通知): "
                          f"{str(se)[:100]}", file=sys.stderr)
            _r = notify_scan_result(
                int(job_id) if job_id else 0,
                title=f"📊 后台扫描完成（{_kind}）",
                n_ok=(nres[0] if nres else None),
            )
            print(f"[W128] 飞书通知: text={_r.get('text_ok')} "
                  f"report={_r.get('report_url') or '无'}", flush=True)
        except Exception as e:  # noqa: BLE001 通知失败不影响扫描
            print(f"[W128] 飞书通知跳过: {str(e)[:120]}", file=sys.stderr)
    return rc


def _cmd_scan_body(args: argparse.Namespace, *,
                   progress_cb=None, job_holder=None,
                   result_holder=None) -> int:
    """处理 `czsc-mi scan`：全市场/自选/板块扫描并落 scan_jobs/scan_results；W69 起结果合并三浪主升结论并输出组合总风险；可选 --report 生成日报、--signal 过滤；末尾做 suffix_orphans 硬失败检查。"""
    from ..core.scan_signals import filter_by_signal
    from ..services import watchlist as _wl
    from ..services.scan import scan_market

    _print_db_fingerprint()
    # W94/D：历史回放入口。校验日期 → 注入 cfg + env（全链路 MarketDataClient
    # 生效，含进程池 worker / 报告新建的 service）→ 独立 replay 台账 →
    # 强制关闭 auto_sync（回放绝不把行情同步到最新，否则未来数据入库）。
    as_of = (getattr(args, "as_of", None) or "").strip()[:10]
    if as_of:
        import re as _re
        if not _re.fullmatch(r"\d{4}-\d{2}-\d{2}", as_of):
            print("[--as-of] 日期格式应为 YYYY-MM-DD，例如 --as-of 2026-10-23",
                  file=sys.stderr)
            return 2
        cfg = dict(args.cfg or {})
        cfg["as_of"] = as_of
        args.cfg = cfg
        os.environ["MYSTERY_AS_OF"] = as_of
        print(f"[W94/D] 历史回放 as_of={as_of}：K 线严格截断到该日及之前；"
              "独立台账 scan_type=replay；报告带 _回放_ 后缀，不覆盖当日正式日报。"
              "（回放 ≠ 实盘，仅复现历史截面）", file=sys.stderr)
    # --watchlist 自选扫描默认不设 limit（全自选）；--market 全市场不限只数；
    # 其余全市场防呆默认 100（W88：Web 后台按钮走 --market 才能扫全 5579 只）
    if args.limit is None:
        args.limit = None if (args.watchlist
                             or getattr(args, 'market', False)) else 100
    watchlist = _wl.load_watchlist() if args.watchlist else None
    board = getattr(args, 'board', None)
    if board:
        # 按板块扫描：忽略 --watchlist（板块 universe 优先）
        watchlist = None
    results = scan_market(limit=args.limit, include_detail=True,
                          min_score=args.min_score, cfg=args.cfg,
                          no_persist=args.no_persist,
                          watchlist=watchlist, board=board,
                          force=getattr(args, 'force', False),
                          auto_sync=(False if as_of
                                     else not getattr(args, 'no_auto_sync', False)),
                          resume=getattr(args, 'resume', False),
                          scan_type=("replay" if as_of else None),
                          progress_cb=progress_cb,
                          job_holder=job_holder)
    if result_holder is not None:
        result_holder.append(len(results))
    if args.report and results:
        _write_scan_report(results, args,
                           job_id=(job_holder[0] if job_holder else None))
    # W69：组合摘要基于过滤前的完整结果（与日报 / Web 同口径）
    from ..services.wave3_scan import wave3_summary_line
    _w3_line = wave3_summary_line(results)
    if args.signal:
        results = filter_by_signal(results, args.signal)
    for r in results:
        if r.get("chip_low"):
            chip_s = "是"
        elif r.get("chip_low_unknown"):
            chip_s = "未知"
        elif r.get("chip_quiet"):
            chip_s = "缩量高位"
        else:
            chip_s = "否"
        trn = r.get("turnover_20")
        trn_s = f"{float(trn):.2f}%" if trn is not None else "-"
        pos = r.get("price_pos")
        pos_s = f"{float(pos) * 100:.1f}%" if pos is not None else "-"
        w3v = (r.get('wave3') or {}).get('verdict', '-')
        print(f"{r.get('symbol')} {(r.get('name') or '未知'):　<6} "
              f"score={r.get('score')} chip_low={chip_s} "
              f"20日换手={trn_s} 回撤={pos_s} 三浪={w3v} "
              f"{r.get('advice', '')}")
    n_tr = sum(1 for r in results if r.get('true_resonance'))
    n_vap = sum(1 for r in results if r.get('vap_atr_break'))
    n_chip = sum(1 for r in results if r.get('chip_low'))
    n_unknown = sum(1 for r in results if r.get('chip_low_unknown'))
    n_quiet = sum(1 for r in results if r.get('chip_quiet'))
    print(f"\n共 {len(results)} 只 | 真三振 {n_tr} | VAP-ATR突破 {n_vap} | "
          f"筹码低位 {n_chip}（换手未知 {n_unknown} / 高位缩量 {n_quiet}）")
    if _w3_line:
        print(f"\n[三浪主升] {_w3_line}")
    if (rc := _suffix_orphans_hard_fail()):
        return rc
    return 0


def _cmd_yearline_wave(args: argparse.Namespace) -> int:
    """W178：`czsc-mi yearline-wave` — 250 日线主升浪战法扫描（只读、不评分）。

    逐票评估六要素（平粘翘穿踩涨）→ 五阶段 → 有效跌破止损，参数从运行时
    覆盖层读取（与 Web 参数页同源）。只读本地日 K，不写 scan_jobs。
    """
    from ..services import runtime_settings as rts
    from ..services.yearline_wave_scan import evaluate_one, params_from_settings
    from ..store.db import MysteryDB

    _print_db_fingerprint()
    params = params_from_settings()
    db = MysteryDB(args.db) if getattr(args, "db", None) else MysteryDB()
    symbols = list(args.symbols or [])
    if not symbols and getattr(args, "watchlist", True):
        try:
            from ..services import watchlist as _wl
            symbols = list(_wl.load_symbols() or [])
        except Exception:
            symbols = []
    if args.limit:
        symbols = symbols[:args.limit]
    rows = []
    for sym in symbols:
        try:
            r = evaluate_one(db, sym, params=params)
        except Exception as exc:  # noqa: BLE001
            r = {"verdict": "回避", "reason": str(exc)[:60]}
        r = {"symbol": sym, **r}
        rows.append(r)
    if args.json:
        print(json.dumps({"params": params, "results": rows},
                         ensure_ascii=False, indent=2))
        return 0
    print(f"\n250 日线主升浪扫描 | {len(rows)} 只 | 参数来自运行时覆盖层")
    print("-" * 96)
    print(f"{'代码':<12} {'结论':<6} {'阶段':<18} {'平':<3} {'粘':<3} {'翘':<3} "
          f"{'穿':<3} {'踩':<3} {'涨':<3} {'距年线%':>8} {'止损':>9}")
    print("-" * 96)
    for r in rows:
        def mk(k):
            v = r.get(k)
            return '✅' if v else ('❌' if v is False else '-')
        print(f"{r.get('symbol', ''):<12} {r.get('verdict', '-'):<6} "
              f"{str(r.get('stage_name') or '-'):<18} "
              f"{mk('平'):<3} {mk('粘'):<3} {mk('翘'):<3} {mk('穿'):<3} "
              f"{mk('踩'):<3} {mk('涨'):<3} "
              f"{str(r.get('d250') or '-'):>8} {str(r.get('stop') or '-'):>9}")
    from ..core.yearline_wave import DISCLAIMER
    print("\n" + DISCLAIMER)
    return 0


def _cmd_wave3(args: argparse.Namespace) -> int:
    """处理 `czsc-mi wave3`：三浪主升策略扫描（只读、不评分、不写 scan_jobs）。

    逐票评估日/周/月位置 → 三浪结构 → 九条铁律 → 十步流程 → 仓位，
    再按相关系数合成组合总风险并给出仓位缩放；末尾固定打印策略免责声明。
    """
    from ..services.wave3_scan import scan_wave3

    _print_db_fingerprint()
    result = scan_wave3(
        symbols=args.symbols, watchlist=args.watchlist, market=args.market,
        limit=args.limit, equity=args.equity, risk_pct=args.risk_pct,
        cfg=args.cfg, strict=args.strict, offline=not args.online,
        lot_size=args.lot_size, max_position_pct=args.max_position_pct,
        max_total_risk_pct=args.max_total_risk_pct,
        high_corr=args.high_corr, min_bars=args.min_bars)
    if args.json:
        print(json.dumps(result, ensure_ascii=False, indent=2))
        return 0

    acc = result["account"]
    meta = result["meta"]
    port = result["portfolio"]
    print(f"\n三浪主升策略扫描 | {meta['universe']} | 数据源 {meta['source']} | "
          f"请求 {meta['requested']} 只 / 有效 {meta['loaded']} 只 / "
          f"失败 {len(meta['failed'])} 只")
    print(f"账户总资金 {acc['equity']:,.2f} | 单笔风险比例 {acc['risk_pct'] * 100:.2f}% | "
          f"整手 {acc['lot_size']} 股 | 铁律严格模式 {'开' if acc['strict'] else '关'}")
    print("-" * 118)
    # W76：名称在前、代码在后（与 Web / Excel 汇总同口径）。
    print(f"{'名称':<8} {'代码':<12} {'月/周/日位置':<16} {'阶段':<12} "
          f"{'铁律':<8} {'买入':>9} {'止损':>9} {'仓位(手)':>10} {'风险额':>11}  结论")
    print("-" * 118)
    shown = 0
    for r in result["results"]:
        wf = r["workflow"]
        if wf["stage"] < args.min_stage:
            continue
        shown += 1
        pos = r["positions"]
        zone = (f"{pos['月线']['位置']}/{pos['周线']['位置']}/"
                f"{pos['日线']['位置']}")
        rules = r["rules"]
        s = r["sizing"]
        entry = r["wave"].get("entry_price")
        stop = r["wave"].get("stop_price")
        hard_s = f"{rules['hard_pass']}/{rules['hard_total']}"
        entry_s = f"{entry:.2f}" if entry is not None else "-"
        stop_s = f"{stop:.2f}" if stop is not None else "-"
        print(f"{(r['name'] or '未知'):　<6} {r['symbol']:<12} {zone:<16} "
              f"{r['wave']['phase']:<12} {hard_s:<8} "
              f"{entry_s:>9} {stop_s:>9} "
              f"{s['suggested_lots']:>10} "
              f"{s['suggested_risk_amount']:>11,.2f}  {r['verdict']}")
    print("-" * 118)
    print(f"显示 {shown} 只 | 候选 {result['candidates']} 只 | 进展最快 "
          f"第 {max((x['workflow']['stage'] for x in result['results']), default=0)} 步")

    print("\n组合总风险（相关性加权，非各笔简单相加）")
    div_s = ("-" if port["diversification_ratio"] is None
             else str(port["diversification_ratio"]))
    pct_s = ("-" if port["total_risk_pct"] is None
             else f"{port['total_risk_pct']}%")
    print(f"  各笔风险简单相加 {port['sum_risk']:,.2f} | 组合总风险 "
          f"{port['portfolio_risk']:,.2f} | 分散比 {div_s}")
    print(f"  占权益 {pct_s} | 风险预算上限 "
          f"{port['max_total_risk_pct'] * 100:.1f}% | 仓位缩放 x{port['scale_down']} | "
          f"缩放后风险合计 {port['adjusted_sum_risk']:,.2f}")
    if port["high_corr_pairs"]:
        pairs = "、".join(f"{x['a']}~{x['b']}({x['rho']})"
                         for x in port["high_corr_pairs"][:5])
        print(f"  高度相关标的 {len(port['high_corr_pairs'])} 对：{pairs}")
    if port["assumed_pairs"]:
        print(f"  相关性样本不足按 0 处理的对 {len(port['assumed_pairs'])} 对"
              "（未知不等于不相关，详见 --json）")
    if port.get("matrix_psd") is False:
        print("  警告：相关系数矩阵非半正定，合成风险已截断，请复核数据")

    if args.verbose:
        focus = [r for r in result["results"] if r["verdict"] == "候选"]
        if not focus:
            focus = result["results"][:1]
        for r in focus:
            print(f"\n[{r['symbol']} {r['name']}] {r['verdict']} — {r['verdict_reason']}")
            print("  九条铁律：")
            for item in r["rules"]["rules"]:
                mark = "通过" if item["passed"] else (
                    "未过(否决)" if item["severity"] == "hard" else "偏好未达")
                print(f"    {item['no']}. [{item['severity']}] {mark} "
                      f"{item['text']} — {item['reason']}")
            print("  十步流程：")
            for st in r["workflow"]["steps"]:
                print(f"    {st['no']:2d}. [{st['status']}] {st['name']}")
            print(f"  下一步：{r['workflow']['next_action']}")

    print(f"\n{result['motto']}")
    print(f"{result['disclaimer']}")
    return 0


def _cmd_sync(args: argparse.Namespace) -> int:
    """处理 `czsc-mi sync`：多周期行情同步（断点续跑；days/force/symbols/limit），输出 JSON。"""
    from ..services.sync import sync_market

    periods = list(dict.fromkeys(args.period or ['daily']))
    out = sync_market(days=args.days, force=args.force,
                      symbols=args.symbols, limit=args.limit,
                      cfg=args.cfg, periods=periods)
    print(json.dumps(out, ensure_ascii=False))
    return 0


def _cmd_daily_rebuild(args: argparse.Namespace) -> int:
    """处理 `czsc-mi daily-rebuild`（W185-C）：收盘后用定稿数据覆盖当日日K。"""
    from ..services.daily_rebuild import rebuild_today_daily
    out = rebuild_today_daily(cfg=args.cfg, symbols=args.symbols,
                              all_market=args.all_market, date=args.date,
                              limit=args.limit)
    print(json.dumps(out, ensure_ascii=False, default=str))
    return 0 if out.get('ok') else 1


def _cmd_valuation_sync(args: argparse.Namespace) -> int:
    """处理 `czsc-mi valuation-sync`（W187）：收盘后批量同步估值+股息率。"""
    from ..services.valuation_sync import sync_valuations
    out = sync_valuations(cfg=args.cfg, symbols=args.symbols,
                          all_market=args.all_market, limit=args.limit,
                          skip_dividend=args.skip_dividend, force=args.force)
    print(json.dumps(out, ensure_ascii=False, default=str))
    return 0 if out.get('ok') else 1


def _cmd_rebuild(args: argparse.Namespace) -> int:
    """W190：`czsc-mi rebuild --target X` 单项数据全量重建。

    带 ``--bg-task-id`` 时把进度/终态写 bg_task_log 台账（供 Web「数据维护」
    页跨进程渲染），无该参数时行为等价直接调用。
    """
    from ..services import bg_task_log as _btl
    from ..services.data_rebuild import run_rebuild

    tid = getattr(args, "bg_task_id", None)
    db_path = _btl.db_path_of(getattr(args, "cfg", None))
    if tid:
        _btl.log_progress(db_path, tid, 0, 1, f"启动重建 {args.target}")

    def _cb(done, total, stage=""):
        if tid:
            _btl.log_progress(db_path, tid, done, total, stage)

    try:
        out = run_rebuild(args.target, cfg=args.cfg, progress_cb=_cb,
                          days=getattr(args, "days", None),
                          limit=getattr(args, "limit", None),
                          force=getattr(args, "force", True),
                          skip_dividend=getattr(args, "skip_dividend", False))
        rc = 0 if out.get("ok") else 1
    except Exception as e:  # noqa: BLE001
        out = {"ok": False, "note": f"重建命令失败: {str(e)[:160]}"}
        rc = 1
    print(json.dumps(out, ensure_ascii=False, default=str))
    if tid:
        _btl.log_finish(db_path, tid, "done" if rc == 0 else "error",
                        error="" if rc == 0 else out.get("note", "")[:300])
    return rc


def _cmd_sync_shares(args: argparse.Namespace) -> int:
    """处理 `czsc-mi sync-shares`：流通股本快照刷新；--from-adjustments 走除权事件增量路径（无事件零 HTTP 秒回）。"""
    from ..services.sync_shares import sync_shares

    if getattr(args, 'from_adjustments', False):
        from ..services.sync_shares import sync_shares_from_adjustments
        out = sync_shares_from_adjustments(since=args.since)
        print(json.dumps(out, ensure_ascii=False))
        return 0    # 无事件/表缺失均为正常路径（周对账兜底），不阻塞管线

    codes = None
    if args.watchlist:
        from ..services.watchlist import load_watchlist
        codes = load_watchlist()
    out = sync_shares(codes=codes, force=args.force,
                      fresh_skip_days=getattr(args, 'fresh_skip_days', None))
    print(json.dumps(out, ensure_ascii=False))
    return 0 if out.get('fetched') else 1


def _cmd_sync_turnover(args: argparse.Namespace) -> int:
    """处理 `czsc-mi sync-turnover`：每日空 turn 本地回算（纯派生不打 HTTP）；自检 calc_float 异常时非零退出。"""
    from datetime import datetime

    from ..services.sync_turnover import sync_turnover
    from ..services.watchlist import load_watchlist
    from ..store.db import MysteryDB

    db = MysteryDB()
    _print_db_fingerprint()  # W31b：换手派生同样先亮库
    trade_date = args.date or datetime.now().strftime('%Y-%m-%d')
    codes = load_watchlist() if args.watchlist else None
    out = sync_turnover(trade_date, codes=codes, db=db,
                        backfill_days=args.backfill_days)
    print(json.dumps(out, ensure_ascii=False))
    # 观测补丁：可填的根存在却一根没写 → 派生环节故障（as_of/量单位/
    # code 映射问题），stderr 打 ERROR 且非零退出，让 pipeline_status
    # 的 turnover_derive=fail 可见。回填模式（backfill_days）跳过此判：
    # 回填合法地可能一根都不填（全部 date<as_of 属预期 skipped）。
    if not args.backfill_days and out.get('calc_float', 0) == 0:
        try:
            from ..adapters.codes import db_code_of
            db_codes = ([db_code_of(c) for c in codes]
                        if codes is not None else None)
            stats = db.turnover_qa_stats(trade_date, codes=db_codes)
            unfilled = ((stats.get('fillable_rows') or 0)
                        - (stats.get('filled_rows') or 0))
            if unfilled > 0:
                print(f"ERROR: sync-turnover {trade_date} "
                      f"calc_float=0 但可填未写 {unfilled} 根 —— "
                      f"查 as_of/量单位/code 映射", file=sys.stderr)
                return 1
        except Exception:
            pass  # 自检本身故障不打断正常派生结果
    return 0


def _turnover_qa_line(db, results, trade_date: str) -> str:
    """日报 QA 行（W26b/W27a）：换手20日覆盖率【自选】与【全市场】双口径
    分列 + chip_low 低位未知只数（只读，不改判、不改阈值）。

    W27a（008.md P0）：全市场口径被 ~5500 只无快照票拉低（当前 44.5%），
    会误导「派生失败」；自选口径才是 18:00 验收指标。两行以 \\n 分隔，
    Excel 分行写、HTML 转 <br>。
    """
    try:
        import math
        import os

        from ..adapters.codes import db_code_of
        from ..services.watchlist import load_watchlist

        # W95/③：--as-of 回放时把 QA 口径对齐历史截面（覆盖率按 as_of 统计），
        # 并明确标注库内 kline_max/as_of_max 是全量最新值、非回放截面。
        _as_of = (os.environ.get("MYSTERY_AS_OF") or "")[:10]
        if _as_of:
            trade_date = _as_of

        def _cov_str(stats) -> str:
            cov = stats.get('coverage')
            cov_s = f"{cov * 100:.1f}%" if cov is not None else "无数据"
            fc = stats.get('fillable_coverage')
            fc_s = (f"{fc * 100:.1f}%" if fc is not None else "—")
            seg = (f"{cov_s}（{stats.get('n_symbols')} 只中 "
                   f"{stats.get('n_with_shares')} 只有股本快照，"
                   f"窗口 {stats.get('window_start')}~{trade_date}）")
            # W28a：可填口径 —— as_of 落在窗口中后段时覆盖率被「依法不填」
            # 的前半段拉低；可填覆盖率才反映派生健康度（目标自选 ≥95%）
            if stats.get('fillable_rows'):
                extra = (f" | 可填覆盖率 {fc_s}"
                         f"（{stats.get('filled_rows')}/"
                         f"{stats.get('fillable_rows')} 根）")
                if stats.get('as_of_min'):
                    extra += (f" | 快照 as_of {stats['as_of_min']}"
                              f"~{stats['as_of_max']}")
                # 观测补丁：把「窗口只有 N 根可填」说成人话，防止把
                # 覆盖率 46% 当成派生故障（可填日从 as_of 起才数得着）
                if stats.get('shortfall_to_20'):
                    extra += (f" | 可填日从 as_of 起还差 "
                              f"{stats['shortfall_to_20']} 个交易日才满 20 根")
                if stats.get('skipped_before_asof'):
                    extra += f" | as_of前空turn {stats['skipped_before_asof']} 根"
                seg += "\n  " + extra.strip(" |")
            return seg

        n_unknown = sum(1 for r in results if r.get('chip_low_unknown'))
        n_turn = sum(1 for r in results
                     if r.get('turnover_20') is not None
                     or (isinstance(r.get('turnover_20'), float)
                         and not math.isnan(r['turnover_20'])))
        # W31b（012.md）：第一行固定标明数据指纹——手动 scan 打到旧库/仓内
        # 空库时，「0 只有股本快照」是库不对，不是快照丢了。
        fp = db.data_fingerprint()
        head = (f"db={fp.get('db_path')} kline_max={fp.get('kline_max')}"
                f" as_of_max={fp.get('as_of_max')}"
                f" orphan={fp.get('suffix_orphans')}")
        if _as_of:
            head += (f"\n  【历史回放 {_as_of}】上述 kline_max/as_of_max 为库内"
                     "全量最新值，非回放截面；本次覆盖率与行业覆盖均按 "
                     f"{_as_of} 统计。")
        warns = []
        if fp.get('kline_max') is None:
            warns.append("WARN: 库内无日K——空库/库不对（检查 MYSTERY_DB_PATH）")
        elif trade_date and fp['kline_max'] < trade_date:
            warns.append(f"WARN: K线止于 {fp['kline_max']}，早于分析日 "
                         f"{trade_date}（未跑当日 sync？）")
        if fp.get('as_of_max') is None:
            warns.append("WARN: 股本快照表为空——可能未用 MYSTERY_DB_PATH "
                         "指向生产库")
        if fp.get('suffix_orphans'):
            warns.append(f"WARN: K线表 {fp['suffix_orphans']} 行后缀格式孤儿"
                         "（W46 回潮：查 upsert _dbcode 归一/外部直写）")
        if warns:
            head += "\n  " + "；".join(warns)
        chip_seg = (f" · 本次报告 chip_low 未知 {n_unknown}/{len(results)} 只"
                    f"（近20日均换手可得 {n_turn} 只）") if results else ""
        lines = [head]
        wl_db = []
        try:
            wl_db = [db_code_of(c) for c in load_watchlist()]
        except Exception:  # noqa: BLE001 自选清单缺失不算 QA 失败
            wl_db = []
        report_symbols = {r.get('symbol') for r in results if r.get('symbol')}
        chip_seg_used = False
        if wl_db:
            seg = chip_seg if report_symbols and \
                {db_code_of(s) for s in report_symbols} == set(wl_db) else ""
            chip_seg_used = bool(seg)
            lines.append("自选 换手20日覆盖率 "
                         + _cov_str(db.turnover_qa_stats(trade_date,
                                                         codes=wl_db)) + seg)
        lines.append("全市场 换手20日覆盖率 "
                     + _cov_str(db.turnover_qa_stats(trade_date))
                     + ("" if chip_seg_used else chip_seg))
        # W32c（013.md）：三振行业腿 sector_kline 覆盖率（只读；缺失保持
        # 未知，禁止成分股抽样）。口径：主行业归一 ths_ 后关联 sector_kline。
        sc = db.sector_coverage_stats(codes=(wl_db or None))
        if sc.get('n_stocks'):
            lines.append(
                f"行业覆盖 watchlist_n={sc['n_stocks']} "
                f"sector_kline_n={sc['n_covered']} "
                f"sector_coverage={sc['coverage']}% "
                f"（行业 {sc['n_sectors_covered']}/{sc['n_sectors']} 个，"
                f"板块K线止于 {sc.get('kline_max')}）")
        # W27b（008.md P3）：管线 2/3 步状态行（daily_pipeline 写 status json；
        # 手动跑报告时文件不存在/过期 → 跳过，不误导）
        try:
            import os

            from ..config import output_dir
            sp = os.path.join(output_dir(), 'pipeline_status.json')
            if os.path.exists(sp):
                with open(sp, encoding='utf-8') as f:
                    st = json.load(f)
                if st.get('date') == datetime.now().strftime('%Y-%m-%d'):
                    # W47（外部 review P0#3）：任一步 fail 时行首打
                    # ⚠️DEGRADED——只写状态值太容易被划过去，带坏覆盖率
                    # （昨日换手/板块）的报告必须一眼可辨。
                    _steps = (('板块K线', st.get('sector_kline_sync')),
                              ('股本刷新', st.get('shares_refresh')),
                              ('换手派生', st.get('turnover_derive')))
                    _bad = [n for n, v in _steps if v != 'ok']
                    if _bad:
                        lines.append("⚠️DEGRADED 管线降级："
                                     + "、".join(_bad) + " 未成功"
                                     "（本报告可能带旧覆盖率，信号慎用）")
                    else:
                        lines.append("管线状态：全部 ok（板块K线/股本/换手）")
            # W28b（009.md）：周日铺盘验收行（7 日内有效）
            wp = os.path.join(output_dir(), 'weekly_shares_status.json')
            if os.path.exists(wp):
                import time as _t
                with open(wp, encoding='utf-8') as f:
                    ws = json.load(f)
                age = (_t.time() - os.path.getmtime(wp)) / 86400
                if age <= 7:
                    mark = "✅" if ws.get('exit') == 0 else "❌"
                    lines.append(
                        f"上周铺盘 {mark}：market_with_shares="
                        f"{ws.get('market_with_shares')}/"
                        f"{ws.get('market_symbols')} "
                        f"(watchlist {ws.get('watchlist_with_shares')}/"
                        f"{ws.get('watchlist_symbols')})")
        except Exception:  # noqa: BLE001 状态缺失不影响 QA
            pass
        return "\n".join(lines)
    except Exception as e:  # noqa: BLE001 QA 失败不阻塞日报
        logger.debug(f"turnover QA 行生成失败: {e}")
        return ""


def _cmd_sector_sync(args: argparse.Namespace) -> int:
    """处理 `czsc-mi sector-sync`：同步板块成分股到 stock_sector_rel。"""
    from ..services.sync import sync_sector_constituents

    out = sync_sector_constituents(args.sector, cfg=args.cfg, limit=args.limit)
    print(json.dumps(out, ensure_ascii=False))
    return 0 if out.get('written') else 1


def _cmd_sector_sync_kline(args: argparse.Namespace) -> int:
    """处理 `czsc-mi sector-sync-kline`：增量同步板块指数日K 到 sector_kline（支持 full_since 全量重建）。"""
    from ..services.sync import sync_sector_kline

    out = sync_sector_kline(cfg=args.cfg, days=args.days,
                            sectors=args.sector, limit=args.limit,
                            full_since=args.full_since)
    print(json.dumps(out, ensure_ascii=False))
    return 0 if out.get('synced') else 1


def _cmd_watchlist_import_tdx(args: argparse.Namespace) -> int:
    """处理 `watchlist import-tdx`：从通达信 zxg.blk 导入自选（合并不覆盖）。"""
    from ..services import watchlist as _wl

    r = _wl.import_from_tdx(args.cfg)
    if not r.get('path'):
        print("未找到通达信自选文件 zxg.blk（设 TDX_VIPDOC_DIR / TDX_BLOCKNEW_DIR）",
              file=sys.stderr)
        return 1
    print(json.dumps(r, ensure_ascii=False))
    return 0


def _cmd_watchlist_export(args: argparse.Namespace) -> int:
    """处理 `watchlist export`：导出自选股到 stdout 或 --out 文件。"""
    from ..services import watchlist as _wl

    text = _wl.export_watchlist(args.format)
    if getattr(args, "out", None):
        with open(args.out, "w", encoding="utf-8") as f:
            f.write(text)
        print(f"已导出 {len(_wl.load_watchlist())} 只 → {args.out}（格式 {args.format}）")
    else:
        sys.stdout.write(text)
    return 0


def _cmd_watchlist_import(args: argparse.Namespace) -> int:
    """处理 `watchlist import`：从 --in 文件或 stdin 导入自选（去重合并/覆盖）。"""
    from ..services import watchlist as _wl

    if getattr(args, "infile", None):
        with open(args.infile, encoding="utf-8") as f:
            text = f.read()
    else:
        text = sys.stdin.read()
    try:
        r = _wl.import_watchlist(text, fmt=args.format, mode=args.mode)
    except Exception as e:
        print(f"导入失败: {e}", file=sys.stderr)
        return 1
    print(json.dumps(r, ensure_ascii=False))
    return 0


def _cmd_watchlist_hold(args: argparse.Namespace) -> int:
    """处理 `watchlist hold`：标记/取消持仓股（W113）。"""
    from ..services import watchlist as _wl

    codes = args.codes or []
    if not codes:
        print("用法: czsc-mi watchlist hold <代码...> [--off]（--off 取消持仓）",
              file=sys.stderr)
        return 1
    if args.off:
        n = _wl.set_held_many(codes, held=False)
        print(f"已取消持仓标记 {n} 只")
    else:
        n = _wl.set_held_many(codes, held=True)
        print(f"已标记持仓 {n} 只")
    print("当前持仓股: " + (", ".join(_wl.held_codes()) or "（无）"))
    return 0


def _cmd_watchlist_priority(args: argparse.Namespace) -> int:
    """处理 `watchlist priority <级别> <代码...>`：设置盘中通知级别（W192）。"""
    from ..services import watchlist as _wl
    from ..adapters.codes import normalize_symbol

    level = int(args.level)
    n = _wl.set_priority_many(args.codes or [], level)
    print(f"已设置优先级 {level}：{n} 只")
    for code in (args.codes or []):
        try:
            sym = normalize_symbol(str(code))
        except Exception:
            continue
        print(f"  {sym}: 级别={_wl.priority_of(sym)} 持仓={_wl.is_held(sym)}")
    return 0


def _cmd_sync_tdx_boards(args: argparse.Namespace) -> int:
    """处理 `watchlist sync-boards`：同步 tdx_local 自选板块（增量合并/覆盖/dry-run）。"""
    from ..services import watchlist as _wl

    r = _wl.sync_tdx_boards(args.cfg, boards=args.boards,
                            force_full=args.force_full, dry_run=args.dry_run)
    if not r.get("boards") and not r.get("dry_run"):
        print("未找到通达信自选板块（T0002/blocknew/*.blk；设 TDX_VIPDOC_DIR / "
              "TDX_BLOCKNEW_DIR）", file=sys.stderr)
        return 1
    print(json.dumps(r, ensure_ascii=False, indent=1))
    return 0


def _cmd_refresh_board_names(args: argparse.Namespace) -> int:
    """处理 `watchlist refresh-board-names`：仅刷新板块展示名（不动自选成员）。"""
    from ..services import watchlist as _wl

    r = _wl.refresh_board_names(args.cfg)
    print(json.dumps(r, ensure_ascii=False, indent=1))
    return 0 if r.get("ok") else 1


def _cmd_cleanup(args: argparse.Namespace) -> int:
    """W101：定时清理历史数据（scan_results/陈旧缓存/冗余日K/可选VACUUM）。

    默认 dry-run 只统计不删；--apply 真删。策略可用 env 覆盖：
      MYSTERY_CLEAN_SCAN_DAYS / MYSTERY_CLEAN_REPLAY_DAYS /
      MYSTERY_CLEAN_CACHE_DAYS / MYSTERY_CLEAN_KLINE_CAP /
      MYSTERY_CLEAN_VACUUM_RATIO
    """
    from ..services.retention import run_cleanup, format_report
    from ..store._repos._helpers import _DEFAULT_DB

    db_path = getattr(args, "db", None) or _DEFAULT_DB
    kw: dict = {
        "apply": bool(args.apply),
        "do_vacuum": not args.no_vacuum,
    }
    for name in ("scan_days", "replay_days", "cache_days", "kline_cap"):
        val = getattr(args, name, None)
        if val is not None:
            kw[name] = int(val)
    if getattr(args, "vacuum_ratio", None) is not None:
        kw["vacuum_ratio"] = float(args.vacuum_ratio)

    result = run_cleanup(db_path, **kw)
    if getattr(args, "json", False):
        print(json.dumps(result, ensure_ascii=False, default=str))
    else:
        print(format_report(result))
    return 0 if result.get("ok") else 1


def _cmd_minute_macd(args: argparse.Namespace) -> int:
    """W103：自选股30min K线同步 + 30/60min MACD金叉死叉监控。

    仅自选股、只分析MACD、只上报金叉死叉变更；通知走 Hermes 飞速通道。
    """
    from ..services import minute_macd as mm

    action = getattr(args, "mm_action", "run") or "run"
    if action == "sync":
        result = mm.sync_watchlist_min30()
        print(json.dumps(result, ensure_ascii=False, default=str))
    elif action == "rebuild":
        result = mm.rebuild_history(limit=getattr(args, "limit", None))
        print(json.dumps(result, ensure_ascii=False, default=str))
    elif action == "rebuild-60m":
        result = mm.rebuild_60m_from_30m()
        print(json.dumps(result, ensure_ascii=False, default=str))
    elif action == "detect":
        result = mm.detect_crosses(first_run_all=not getattr(args, "no_first_all", False))
        # 只输出变更事件（详情不打印，避免刷屏）
        out = {"first_run": result["first_run"],
               "event_count": len(result["events"]),
               "events": result["events"]}
        if result["events"] and not getattr(args, "no_notify", False):
            text = mm.format_notification(result["events"], result["first_run"])
            out["notified"] = mm.send_notification(text)
        else:
            out["notified"] = False
        print(json.dumps(out, ensure_ascii=False, default=str))
    else:  # run = sync + detect + notify
        result = mm.run_once(sync_first=not getattr(args, "no_sync", False))
        print(json.dumps(result, ensure_ascii=False, default=str))
    return 0


def _cmd_audit(args: argparse.Namespace) -> int:
    """只读数据质量审计（不改变任何写入行为）。"""
    from ..store import db as dbmod
    from ..store.audit import audit_kline
    db = dbmod.MysteryDB()
    report = audit_kline(db.db_path, period=args.period)
    if args.json:
        print(json.dumps(report, ensure_ascii=False, default=str))
        return 0
    print(f"数据库: {report['db_path']}")
    print(f"周期: {report['period']}  总行数: {report['row_count']}")
    checks = report["checks"]
    print("--- 质量问题 ---")
    print(f"  重复主键 (code,date,period): {checks['duplicate_pk']}")
    print(f"  空/非正收盘价:               {checks['null_or_nonpos_close']}")
    print(f"  OHLC 逻辑错误:               {checks['invalid_ohlc']}")
    print(f"  量>0 但额缺失:               {checks['volume_no_amount']}")
    print(f"  交易日跳空(>7天):            {checks['date_gaps_gt_7d']}")
    # W81：换手缺失（轻量，仅查最新交易日）
    if "turnover_zero_recent" in checks:
        print(f"  换手缺失({checks.get('latest_trade_date', '')}): "
              f"{checks['turnover_zero_recent']} 只，占比 "
              f"{checks.get('turnover_zero_ratio')}")
        if checks.get("turnover_missing_likely"):
            print("  ⚠️ 当日换手缺失占比 >50%，疑似数据源/股本快照缺失"
                  "（勿当成真实缩量）")
    if args.verbose:
        for key in ("duplicate_pk", "null_or_nonpos_close", "invalid_ohlc",
                    "volume_no_amount", "date_gaps_gt_7d",
                    "turnover_zero_recent"):
            samples = report["samples"].get(key) or []
            if samples:
                print(f"\n样本[{key}]（前 {len(samples)} 条）:")
                for s in samples[:20]:
                    print("  ", s)
    return 0


def main(argv: Optional[list] = None) -> int:
    # 未设 THS 路径时自动补 sibling Financial-API 默认（须在 load_config 前）
    """czsc-mi 命令入口：注入默认 THS 环境后构建 argparse 子命令（analyze/daily/scan/wave3/sync/sync-shares/sync-turnover/sector-sync/sector-sync-kline/watchlist/audit/cleanup/minute-macd），分发到各 _cmd_*；统一映射 NotImplementedError(2)/TaskBusyError(3)/通用异常(1)。"""
    _ensure_default_ths_env()
    parser = argparse.ArgumentParser(prog="czsc-mi", description="Mistery 趋势交易分析")
    sub = parser.add_subparsers(dest="cmd", required=True)

    p = sub.add_parser("analyze", help="单票深度分析")
    p.add_argument("--stock", required=True, help="sh600519 / 600519.SH")
    p.add_argument("--quick", action="store_true", help="跳过明细（扫描模式）")
    p.set_defaults(func=_cmd_analyze)

    p = sub.add_parser("daily", help="日报：AnalysisResult → Excel/HTML 落盘")
    p.add_argument("--watchlist", action="store_true",
                   help="读自选股 data/watchlist.json（默认）")
    p.add_argument("--workers", type=int, default=4,
                   help="并发分析线程数（默认 4）")
    p.add_argument("--symbols", nargs="*", default=None, help="临时指定代码")
    p.add_argument("--limit", type=int, default=None)
    p.add_argument("--min-score", type=float, default=None)
    p.set_defaults(func=_cmd_daily)

    p = sub.add_parser("scan", help="全市场扫描（写 scan_jobs/scan_results）")
    p.add_argument("--watchlist", action="store_true",
                   help="只扫自选股（避免全市场，daily 流程默认）")
    p.add_argument("--limit", type=int, default=None,
                   help="最多扫 N 只（--watchlist 时默认全自选；全市场默认 100）")
    p.add_argument("--min-score", type=float, default=None)
    p.add_argument("--signal", default=None,
                   choices=["vap_atr", "chip_low", "true_resonance",
                            "three_resonance"],
                   help="只保留该信号的结果（W72 新增 three_resonance："
                        "大盘向上+行业向上+个股严格腿成立的三级共振）")
    p.add_argument("--report", action="store_true",
                   help="扫描后生成 Excel/HTML 日报（定时任务用，文件名同 daily）")
    p.add_argument("--no-persist", action="store_true", help="只打印不写库")
    p.add_argument("--force", action="store_true",
                   help="跳过 W25 扫描互斥锁（并发危险，仅调试用）")
    p.add_argument("--no-auto-sync", action="store_true",
                   help="扫描前不自动同步行情（默认：已收盘落后→全量同步，"
                        "未收盘→仅更新本次扫描股票）")
    p.add_argument("--board", default=None,
                   help="仅扫某个 tdx_local 自选板块（需先 sync-tdx-boards 同步；"
                        "覆盖 --watchlist）")
    p.add_argument("--resume", action="store_true",
                   help="断点续跑：复用同 scan_type+交易日 的最近 job，"
                        "跳过已完成个股，按 chunk 增量落库（崩溃可二次续跑）")
    p.add_argument("--market", action="store_true",
                   help="W88：全市场不限只数（取消 --limit 默认 100 的防呆；"
                        "Web 后台「扫描全部股票」走此参数）")
    p.add_argument("--bg-task-id", default=None,
                   help="W88：Web 后台任务台账 id；传入后 CLI 自行写进度/终态，"
                        "供页面跨进程渲染（普通命令行无需设置）")
    p.add_argument("--as-of", dest="as_of", default=None, metavar="YYYY-MM-DD",
                   help="W94/D：历史回放——所有 K 线（个股/指数）严格截断到该日"
                        "及之前，杜绝未来函数；独立台账 scan_type=replay，"
                        "报告文件名带 _回放_ 后缀，不覆盖当日正式日报。"
                        "「回放 ≠ 实盘」，仅用于复现历史截面，如 --as-of 2026-10-23")
    p.set_defaults(func=_cmd_scan)

    p = sub.add_parser("sync", help="行情同步（断点续跑，支持多周期）")
    p.add_argument("--period", action="append",
                   choices=["daily", "weekly", "monthly"],
                   help="可重复：--period daily --period weekly")
    p.add_argument("--days", type=int, default=365)
    p.add_argument("--force", action="store_true", help="强制全量（勿轻易使用）")
    p.add_argument("--symbols", nargs="*", default=None)
    p.add_argument("--limit", type=int, default=None)
    p.set_defaults(func=_cmd_sync)

    p = sub.add_parser(
        "daily-rebuild", help="W185-C：收盘后强制重建当日日K（覆盖盘中半成品bar）")
    p.add_argument("--symbols", nargs="*", default=None,
                   help="指定代码；缺省=自选股（--all 时忽略）")
    p.add_argument("--all", dest="all_market", action="store_true",
                   help="全市场重建（耗时，谨慎；盘中会直接拒绝）")
    p.add_argument("--date", default=None, metavar="YYYY-MM-DD",
                   help="目标交易日（默认最新交易日）")
    p.add_argument("--limit", type=int, default=None)
    p.set_defaults(func=_cmd_daily_rebuild)

    p = sub.add_parser(
        "valuation-sync", help="W187：收盘后批量同步估值(PE/PB/PS)+股息率到本地财务库")
    p.add_argument("--symbols", nargs="*", default=None,
                   help="指定代码；缺省=自选股（--all 时忽略）")
    p.add_argument("--all", dest="all_market", action="store_true",
                   help="全市场同步（耗时，谨慎；盘中会直接拒绝）")
    p.add_argument("--limit", type=int, default=None)
    p.add_argument("--skip-dividend", action="store_true",
                   help="跳过逐票股息（只刷估值，秒级完成）")
    p.add_argument("--force", action="store_true",
                   help="忽略盘中拒绝（调试用）")
    p.set_defaults(func=_cmd_valuation_sync)

    p = sub.add_parser("rebuild", help="W190：各类数据全量重建（Web 数据维护页支撑）")
    p.add_argument("--target", required=True,
                   choices=["indexes", "stocks", "sectors", "daily",
                            "weekly", "monthly", "min30", "financial"],
                   help="重建目标")
    p.add_argument("--days", type=int, default=None,
                   help="日/周/月K重灌天数（默认 365）")
    p.add_argument("--limit", type=int, default=None)
    p.add_argument("--skip-dividend", action="store_true",
                   help="financial 目标跳过逐票股息（只刷 PE/PB）")
    p.add_argument("--no-force", dest="force", action="store_false", default=True,
                   help="不强制全量（默认强制）")
    p.add_argument("--bg-task-id", default=None,
                   help="W190：Web 后台任务台账 id；传入后 CLI 自写进度/终态")
    p.set_defaults(func=_cmd_rebuild)

    p = sub.add_parser("sync-shares",
                       help="流通股本快照刷新（低频：初始化/每周对账/除权事件，W22/W26c）")
    p.add_argument("--force", action="store_true",
                   help="强制全量重拉并写快照（跳过 3%% 跳变过滤）")
    p.add_argument("--watchlist", action="store_true",
                   help="只刷自选股（每周对账必跑）")
    p.add_argument("--from-adjustments", action="store_true",
                   help="W26c：只重拉 MarketDB 除权事件（送转/增发）命中的票；"
                        "无事件零 HTTP 秒回，可安全进每日管线")
    p.add_argument("--since", default=None,
                   help="事件窗口起点 YYYY-MM-DD（默认上次成功对账日，否则近 7 天）")
    p.add_argument("--fresh-skip-days", type=int, default=None,
                   help="W27d：距上次快照 as_of 不足 N 天的票跳过 HTTP"
                        "（周日全市场控批次；--force 时忽略）")
    p.set_defaults(func=_cmd_sync_shares)

    p = sub.add_parser("sync-turnover",
                       help="每日空 turn 回算（纯本地派生，不打 HTTP，W22）")
    p.add_argument("--date", default=None, help="交易日 YYYY-MM-DD（默认今天）")
    p.add_argument("--watchlist", action="store_true",
                   help="只处理自选股（默认全市场）")
    p.add_argument("--backfill-days", type=int, default=None,
                   help="W26b 策略 B：额外回填近 N 自然日内的空 turn"
                        "（不越过各票快照 as_of；仅手动，勿入每日管线）")
    p.set_defaults(func=_cmd_sync_turnover)

    p = sub.add_parser("sector-sync", help="同步板块成分股 → stock_sector_rel")
    p.add_argument("--sector", required=True,
                   help="板块代码（ths_886015 / 886015 / 886015.TI 均可）")
    p.add_argument("--limit", type=int, default=None,
                   help="最多写 N 只成分（调试用）")
    p.set_defaults(func=_cmd_sector_sync)

    p = sub.add_parser("sector-sync-kline",
                       help="增量同步板块指数日K → sector_kline（W39，三振行业腿）")
    p.add_argument("--sector", action="append", default=None,
                   help="指定板块（可重复；缺省 = sector_kline 全部存量板块）")
    p.add_argument("--days", type=int, default=15,
                   help="每板块从库内最新日期前扩 N 天重拉（默认 15）")
    p.add_argument("--limit", type=int, default=None,
                   help="最多同步 N 个板块（调试用）")
    p.add_argument("--full-since", default=None, metavar="YYYY-MM-DD",
                   help="清空 sector_kline 后自该日全量重灌（W39 date_ms 错位"
                        "重建专用；常规增量勿用）")
    p.set_defaults(func=_cmd_sector_sync_kline)

    p = sub.add_parser("watchlist", help="自选股管理")
    wsub = p.add_subparsers(dest="wl_cmd", required=True)
    wp = wsub.add_parser("import-tdx", help="从通达信本地自选 zxg.blk 导入（合并不覆盖）")
    wp.set_defaults(func=_cmd_watchlist_import_tdx)
    wp = wsub.add_parser("export", help="导出自选股（json/csv/txt/ths/tdx，默认 json）")
    wp.add_argument("--format", "-f", default="json", choices=["json", "csv", "txt", "ths", "tdx"],
                    help="导出格式：json 完整/csv 表格/txt 纯代码/ths 同花顺/tdx 通达信")
    wp.add_argument("--out", "-o", default=None,
                    help="输出文件；省略则打印到 stdout")
    wp.set_defaults(func=_cmd_watchlist_export)
    wp = wsub.add_parser("import", help="导入自选股（自动识别 json/csv/txt，去重合并）")
    wp.add_argument("--infile", "-i", default=None,
                    help="输入文件；省略则从 stdin 读取")
    wp.add_argument("--format", "-f", default="auto",
                    choices=["auto", "json", "csv", "txt", "ths", "tdx"],
                    help="导入格式：auto 自动识别（默认）/ths 同花顺/tdx 通达信")
    wp.add_argument("--mode", default="merge", choices=["merge", "replace"],
                    help="merge 合并去重（默认）/replace 整体覆盖")
    wp.set_defaults(func=_cmd_watchlist_import)
    wp = wsub.add_parser("hold", help="标记/取消持仓股（W113，影响飞书通知分组）")
    wp.add_argument("codes", nargs="+", help="股票代码（可多个）")
    wp.add_argument("--off", action="store_true", help="取消持仓标记（默认标记持仓）")
    wp.set_defaults(func=_cmd_watchlist_hold)
    wp = wsub.add_parser("priority",
                         help="设置自选股盘中通知级别（W192：1/2/3/9，持仓恒为最高挡）")
    wp.add_argument("level", type=int, choices=[1, 2, 3, 9],
                    help="级别：1/2/3 从高到低，9=默认（最低）")
    wp.add_argument("codes", nargs="+", help="股票代码（可多个）")
    wp.set_defaults(func=_cmd_watchlist_priority)
    wp = wsub.add_parser("sync-boards",
                         help="同步 tdx_local 自选板块（默认增量合并；--boards 指定部分，省略则全部）")
    wp.add_argument("--boards", nargs="+", metavar="板块名", default=None,
                    help="仅同步指定板块（可重复）。省略则同步全部板块。")
    wp.add_argument("--force-full", action="store_true",
                    help="整体覆盖而非增量合并（默认增量：保留已有 tdx 条目）")
    wp.add_argument("--dry-run", action="store_true",
                    help="仅预览增删差集，不写任何文件")
    wp.set_defaults(func=_cmd_sync_tdx_boards)
    wp = wsub.add_parser("refresh-board-names",
                         help="仅刷新板块展示名（重读 blocknew.cfg），不动自选股成员")
    wp.set_defaults(func=_cmd_refresh_board_names)

    # W178：250 日线主升浪战法扫描
    p = sub.add_parser(
        "yearline-wave",
        help="250 日线主升浪战法扫描（平粘翘穿踩涨 + 五阶段 + 有效跌破止损）")
    p.add_argument("--symbols", nargs="*", default=None, help="指定代码")
    p.add_argument("--watchlist", action="store_true",
                   help="只扫自选股（默认）")
    p.add_argument("--limit", type=int, default=None, help="最多扫 N 只")
    p.add_argument("--db", default=None, help="数据库路径（默认配置路径）")
    p.add_argument("--json", action="store_true", help="输出完整 JSON")
    p.set_defaults(func=_cmd_yearline_wave)

    p = sub.add_parser(
        "wave3",
        help="三浪主升策略扫描（日/周/月位置 + 九条铁律 + 十步流程 + 组合风险 + 仓位）")
    p.add_argument("--symbols", nargs="*", default=None,
                   help="指定代码（覆盖 --watchlist / --market）")
    p.add_argument("--watchlist", action="store_true",
                   help="只扫自选股（默认；与 --market 互斥，后者优先）")
    p.add_argument("--market", action="store_true",
                   help="扫全市场（建议配合 --limit；覆盖 --watchlist）")
    p.add_argument("--limit", type=int, default=None, help="最多扫 N 只")
    p.add_argument("--equity", type=float, default=None,
                   help="账户总资金（默认 env MYSTERY_WAVE3_EQUITY 或 1000000）")
    p.add_argument("--risk-pct", type=float, default=None,
                   help="单笔风险比例（默认 env MYSTERY_WAVE3_RISK_PCT 或 0.01）")
    p.add_argument("--strict", action="store_true",
                   help="九条铁律第 4/6 条（缩量/放量，原文为「最好」）升级为硬否决")
    p.add_argument("--online", action="store_true",
                   help="走统一多源取数（默认只读本地K线，零网络零写库）")
    p.add_argument("--json", action="store_true", help="输出完整 JSON（便于管道/存档）")
    p.add_argument("--min-stage", type=int, default=1,
                   help="只显示十步流程推进到第 N 步及以上的标的")
    p.add_argument("--verbose", action="store_true",
                   help="对候选逐条打印九条铁律与十步流程")
    p.add_argument("--lot-size", type=int, default=100, help="整手股数（默认 100）")
    p.add_argument("--max-position-pct", type=float, default=None,
                   help="单票市值占权益上限，如 0.2")
    p.add_argument("--max-total-risk-pct", type=float, default=0.06,
                   help="组合总风险占权益上限（默认 6%%）")
    p.add_argument("--high-corr", type=float, default=0.70,
                   help="判定高度相关的 |rho| 阈值（默认 0.70）")
    p.add_argument("--min-bars", type=int, default=60,
                   help="单票最少日K根数（默认 60）")
    p.set_defaults(func=_cmd_wave3)

    p = sub.add_parser("audit", help="只读数据质量审计（重复主键/空收盘价/OHLC异常/跳空）")
    p.add_argument("--period", default="daily",
                   choices=["daily", "weekly", "monthly"])
    p.add_argument("--json", action="store_true", help="输出 JSON（便于 CI/管道）")
    p.add_argument("--verbose", action="store_true", help="打印问题样本")
    p.set_defaults(func=_cmd_audit)

    p = sub.add_parser("cleanup", help="W101：定时清理历史数据（默认 dry-run，--apply 真删）")
    p.add_argument("--apply", action="store_true",
                   help="真删（默认只统计不删，强烈建议先 dry-run）")
    p.add_argument("--db", default=None, help="数据库路径（默认 MYSTERY_DB_PATH）")
    p.add_argument("--scan-days", type=int, default=None,
                   help="扫描历史保留天数（默认 env MYSTERY_CLEAN_SCAN_DAYS=30）")
    p.add_argument("--replay-days", type=int, default=None,
                   help="回放job保留天数（默认 env MYSTERY_CLEAN_REPLAY_DAYS=180）")
    p.add_argument("--cache-days", type=int, default=None,
                   help="分析缓存保留天数（默认 env MYSTERY_CLEAN_CACHE_DAYS=30）")
    p.add_argument("--kline-cap", type=int, default=None,
                   help="每票日K上限根数（默认 env MYSTERY_CLEAN_KLINE_CAP=2000）")
    p.add_argument("--no-vacuum", action="store_true",
                   help="跳过 VACUUM（默认按空闲页阈值触发回收）")
    p.add_argument("--vacuum-ratio", type=float, default=None,
                   help="VACUUM 触发空闲页占比阈值（默认 env=0.15）")
    p.add_argument("--json", action="store_true", help="输出结构化 JSON")
    p.set_defaults(func=_cmd_cleanup)

    # W103：自选股分钟K线 + MACD金叉死叉监控
    p = sub.add_parser("minute-macd", help="W103：自选股30min K线同步 + 30/60min MACD金叉死叉监控（Hermes通知）")
    msub = p.add_subparsers(dest="mm_action")
    msub.add_parser("sync", help="同步自选股30min K线（最近20天，增量）")
    prb = msub.add_parser("rebuild", help="W150：清洗历史污染，全量覆盖自选股30/60m K线")
    prb.add_argument("--limit", type=int, default=None,
                     help="重拉根数（默认 MYSTERY_MIN30_BAR_LIMIT=200，约25天）")
    msub.add_parser("rebuild-60m", help="W150b：用30m聚合口径全量重建60m表，清W122历史残留")
    pd = msub.add_parser("detect", help="检测MACD金叉死叉变更并通知")
    pd.add_argument("--no-first-all", action="store_true",
                    help="首次运行不全部上报（默认首次全报建基线）")
    pd.add_argument("--no-notify", action="store_true",
                    help="只检测不发送通知（调试用）")
    pr = msub.add_parser("run", help="完整流程：同步+检测+通知（默认动作）")
    pr.add_argument("--no-sync", action="store_true", help="跳过同步，只检测+通知")
    p.set_defaults(func=_cmd_minute_macd, mm_action="run")

    # W146：配置驱动的 mi_fav 配置同步（实例无关）
    from ..services import mifav_sync
    mifav_sync.register(sub)
    # W156：个股评论 + 定制观测条件（与/或 + 飞书通知）
    from . import watch_cli
    watch_cli.register(sub)

    args = parser.parse_args(argv)
    args.cfg = load_config()
    try:
        return args.func(args)
    except NotImplementedError as e:
        print(f"[{args.cmd}] 尚未实现（P{e}）", file=sys.stderr)
        return 2
    except TaskBusyError as e:
        # W49：写库任务互斥——同类任务已在跑时给出明确提示（exit 3，
        # 区别于普通失败 1；daily_pipeline.sh 据此识别不重复拉库）
        print(f"[{args.cmd}] 已有任务进行中：{e}。本命令退出，未新开任务。",
              file=sys.stderr)
        return 3
    except Exception as e:  # noqa: BLE001
        print(f"[{args.cmd}] 失败: {e}", file=sys.stderr)
        return 1


if __name__ == "__main__":
    sys.exit(main())

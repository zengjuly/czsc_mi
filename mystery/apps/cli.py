#!/usr/bin/env python3
"""mystery.apps.cli — W597 后仅保留 W525 外部数据源命令入口。

生产所有 czsc_mi 本模块编排（scan/watch/daily/audit/cleanup/rebuild/
minute-macd/mifav-sync/notify 等）已全量 Rust 化，统一走
`mystery-server --cli`；本 CLI 只保留直连在线数据源的 4 条命令：
  sync                        tdx-api / DuckDB 日线行情同步
  daily-rebuild               收盘定稿日K直连重拉（ths_official → tdx_api → tdx_local）
  valuation-sync              Financial-API 估值/股息同步
  sync-shares --from-adjustments  MarketDB raw_adjustment_events 股本事件重拉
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


def main(argv: Optional[list] = None) -> int:
    """注入默认 THS 环境后构建 4 条外部数据源子命令；统一映射 TaskBusyError(3)/通用异常(1)。"""
    _ensure_default_ths_env()
    parser = argparse.ArgumentParser(prog="czsc-mi", description="Mistery 外部数据源 CLI（本模块编排已全量 Rust 化）")
    sub = parser.add_subparsers(dest="cmd", required=True)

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

    args = parser.parse_args(argv)
    args.cfg = load_config()
    try:
        return args.func(args)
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

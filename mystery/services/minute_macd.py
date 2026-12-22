"""mystery.services.minute_macd — 自选股分钟K线同步 + MACD金叉死叉监控（W103）。

设计要点（用户拍板）：
- 仅处理自选股（data/watchlist.json），不碰全市场；
- 只分析 MACD，不跑缠论/共振/评分等重逻辑，避免资源浪费；
- 只上报「金叉/死叉变更」：与上次状态比对，状态翻转才通知；首次运行
  全部上报当前状态（用户选「首次全部上报」）。
- 30min K线存独立表（最近20天）；60min 由 30min 本地聚合后存独立表（W122：
  不再单独请求 hour 数据源，请求减半；实测聚合 MACD 与原生 hour 完全一致）。
- 通知走统一飞书 webhook（mystery.services.feishu，纯标准库），不依赖 Hermes/gateway。
- W113/W192：通知按五档分组——持仓 > 优先级1 > 优先级2 > 优先级3 > 默认9，
  每档内部再按 死叉/60分钟金叉/30分钟金叉 细分，强势自选(站上5周均线)金叉加 🔥 标记；
  5周均线由日K重采样派生，不读滞后的周线表。
"""
from __future__ import annotations

import logging
import os
import time
from concurrent.futures import ThreadPoolExecutor, as_completed
from datetime import datetime
from typing import Dict, List, Optional

from ..adapters import minute_source as ms
from ..core.macd import macd, ma_cross, summarize
from ..services.feishu import send_text as _feishu_send
from ..services.runtime_settings import minute_cross_options
from ..store._repos.min30_repo import Min30Repo

logger = logging.getLogger(__name__)

_MIN_BARS = 40  # MACD 最少根数（W150c：40根足够12/26/9预热+判断；原60过高致30m聚合的57根60m被跳过）

# W184 粘合死区：DIF/DEA 差值小于阈值时判「粘合」，不触发金叉/死叉翻转。
# 阈值 = max(绝对值下限, 相对比例 * max(|DIF|, |DEA|))；
# 默认 0.01 / 0.02（可用 env 覆盖），即 +0.0025 这类噪声级交叉被屏蔽。
_DEADZONE_ABS = float(os.environ.get("MYSTERY_MACD_DEADZONE_ABS", "0.01"))
_DEADZONE_REL = float(os.environ.get("MYSTERY_MACD_DEADZONE_REL", "0.02"))


def _drop_unclosed_bar(bars: List[Dict], now: Optional[datetime] = None) -> List[Dict]:
    """W184：剔除仍在形成中的最后一根 bar，避免盘中半成品触发假交叉。

    30m/60m bar 的 dt 是该 bar 对应时段的**结束时刻**（如 11:00 表示
    10:30-11:00 这根）。盘中若 now 早于该时刻，说明这根还没走完，其 close
    是实时快照、成交量残缺（实测 TCL中环 11:00 那根 vol 仅 2495，正常
    10 万+），DIF/DEA 会在临界点抖动并误报翻转。

    规则：从尾部连续剔除 dt 时刻 > now 的 bar（通常 1 根，午休/收盘后 0 根）。
    这样盘中基于上一根已收盘 bar 判定；收盘后所有 bar 的 dt 已过去，全部保留。
    """
    if not bars:
        return bars
    now = now or datetime.now()
    out = list(bars)
    while out:
        dt_str = out[-1].get("dt") or ""
        try:
            bar_dt = datetime.strptime(dt_str[:16], "%Y-%m-%d %H:%M")
        except (ValueError, TypeError):
            break  # 时间格式异常不过度剔除
        if bar_dt > now:
            out.pop()
        else:
            break
    return out


def _name_of(symbol: str, db=None) -> str:
    try:
        if db is None:
            from ..store.db import MysteryDB
            db = MysteryDB()
        return db.get_stock_name(symbol) or ""
    except Exception:
        return ""


_MIN30_WORKERS = int(os.environ.get("MYSTERY_MIN30_WORKERS", "8"))

# W150：回写窗口——每次同步用 API 最新值覆盖最近 N 根 bar，根治盘中
# 未收盘快照被固化后永不修正的问题（O2/ALT 通知数值不一致的根因）。
# 30m 一天约8根，16根≈2天；60m 由30m聚合同理。可用环境变量调整。
_REWRITE_TAIL = int(os.environ.get("MYSTERY_MIN30_REWRITE_TAIL", "16"))


def _sync_one(repo: "Min30Repo", code: str) -> tuple:
    """同步单只自选股：拉 1 次 30m → 本地聚合 60m → 增量写两表。

    W122 P1/P2a：
    - 只发 **1 次** HTTP（minute30），60m 用 ``ms.aggregate_60min`` 本地派生，
      不再单独请求 hour —— 网络请求减半（249 只：498→249 次）。
    - 实测（200 根 30m → 100 根 60m）MACD 的 dif/dea/hist/state 与原生 hour
      完全一致，且聚合 dt 末根时间戳与原生 hour 同格式（``YYYY-MM-DD HH:MM``），
      故 ``last_dt`` 增量语义不变。
    - repo 自带 RLock + 每操作新连接，线程池并发写库安全。

    返回 ``(got_any: bool, written: int)``。
    """
    got_any = False
    written = 0
    bars30 = ms.fetch_minute_bars(code, "minute30")
    if not bars30:
        return False, 0
    # W150：增量 + 回写最近 N 根。
    # 纯增量（只写 dt > last_dt）会把盘中未收盘快照永久固化：该 bar 的 dt
    # 已不大于 last_dt，收盘后的定稿值再也不会写回，导致 MACD 数值漂移、
    # 多机通知不一致。这里始终用 API 当前值覆盖最近 _REWRITE_TAIL 根，
    # 保证收盘后一轮同步即把半成品刷新为定稿值。upsert 用 INSERT OR REPLACE，
    # 同 dt 覆盖安全，且窗口外历史不动，成本可控（每票每轮多写 <=16 行）。
    tail30 = bars30[-_REWRITE_TAIL:]
    written += repo.upsert_bars(code, tail30, "30m")
    got_any = True
    # 60m：由完整 30m（未裁剪）聚合，保证 ~100 根 > MACD 所需 ~80 根
    # W232：全量覆盖（不再只写 tail16）。aggregate_60min 每2根配对的相位取决于
    # 30m 起点奇偶；历史残留的旧相位 bar 位于 tail 之外时不会被覆盖，导致多机
    # 60m 序列错位、MACD 金叉/死叉判定不一致（O2/O3 报告不一致根因）。upsert 为
    # INSERT OR REPLACE 幂等，全量覆盖用当前统一相位纠正所有 60m bar，成本约
    # 250 行/票/轮，可接受（rebuild-60m 全量 249 票仅 46s）。
    bars60 = ms.aggregate_60min(bars30)
    if bars60:
        written += repo.upsert_bars(code, bars60, "60m")
    return got_any, written


def sync_watchlist_min30(repo: Optional[Min30Repo] = None,
                         codes: Optional[List[str]] = None,
                         verbose: bool = True) -> Dict:
    """同步自选股 30min K线到独立表（增量：只写 last_dt 之后的新bar）。

    W122 P1：线程池并发抓取（默认 8，``MYSTERY_MIN30_WORKERS`` 可调），249 只
    从 ~112s 降到 ~15-25s；P2a：每只只拉 1 次 30m，60m 本地聚合，请求减半。
    返回结构保持兼容（新增 ``workers`` 字段），异常隔离到单只不影响整轮。
    """
    repo = repo or Min30Repo()
    if codes is None:
        from . import watchlist as wl
        codes = wl.load_watchlist()
    ok, fail, written = 0, 0, 0
    t0 = time.time()

    def _safe_sync(code: str) -> tuple:
        try:
            return _sync_one(repo, code)
        except Exception as e:  # pragma: no cover
            logger.debug(f"[min30] sync {code} 失败: {str(e)[:80]}")
            return None, 0  # None = 异常（区别于 got_any=False 的空数据）

    workers = max(1, min(_MIN30_WORKERS, len(codes) or 1))
    if workers == 1:
        results = [_safe_sync(c) for c in codes]
    else:
        with ThreadPoolExecutor(max_workers=workers) as ex:
            futures = {ex.submit(_safe_sync, c): c for c in codes}
            results = [f.result() for f in as_completed(futures)]

    for got, w in results:
        written += w
        if got is None:
            fail += 1
        elif got:
            ok += 1
        else:
            fail += 1

    pruned30 = repo.prune(period="30m")
    pruned60 = repo.prune(period="60m")
    return {"codes_total": len(codes), "ok": ok, "fail": fail,
            "bars_written": written, "bars_pruned": pruned30 + pruned60,
            "elapsed_s": round(time.time() - t0, 1), "workers": workers}


def rebuild_history(repo: Optional[Min30Repo] = None,
                    codes: Optional[List[str]] = None,
                    limit: Optional[int] = None) -> Dict:
    """W150：清洗历史污染——对全部自选股用 API 最新值全量覆盖入库。

    与增量同步不同，rebuild 不依赖 last_dt 判断，直接把 tdx-web 返回的
    最近 ``limit`` 根（默认 MYSTERY_MIN30_BAR_LIMIT）全部 upsert 覆盖，
    用于修正历史上已固化的盘中半成品 bar。30m/60m 均重建。
    返回结构与 sync_watchlist_min30 兼容。
    """
    repo = repo or Min30Repo()
    if codes is None:
        from . import watchlist as wl
        codes = wl.load_watchlist()
    ok, fail, written = 0, 0, 0
    t0 = time.time()

    def _rebuild_one(code: str) -> tuple:
        try:
            bars30 = ms.fetch_minute_bars(
                code, "minute30", limit=limit) if limit else ms.fetch_minute_bars(code, "minute30")
            if not bars30:
                return False, 0
            written = repo.upsert_bars(code, bars30, "30m")
            bars60 = ms.aggregate_60min(bars30)
            if bars60:
                written += repo.upsert_bars(code, bars60, "60m")
            return True, written
        except Exception as e:  # pragma: no cover
            logger.debug(f"[min30] rebuild {code} 失败: {str(e)[:80]}")
            return None, 0

    workers = max(1, min(_MIN30_WORKERS, len(codes) or 1))
    if workers == 1:
        results = [_rebuild_one(c) for c in codes]
    else:
        with ThreadPoolExecutor(max_workers=workers) as ex:
            futures = {ex.submit(_rebuild_one, c): c for c in codes}
            results = [f.result() for f in as_completed(futures)]

    for got, w in results:
        written += w
        if got is None:
            fail += 1
        elif got:
            ok += 1
        else:
            fail += 1
    return {"codes_total": len(codes), "ok": ok, "fail": fail,
            "bars_written": written, "elapsed_s": round(time.time() - t0, 1),
            "rebuild": True}


def rebuild_60m_from_30m(repo: Optional[Min30Repo] = None,
                          codes: Optional[List[str]] = None) -> Dict:
    """W150b：用当前 30m 聚合口径全量重建 60m 表（清历史残留）。

    W122 之前 60m 直接存 tdx 原生 hour（6根/天），W122 改为 30m 聚合
    （4根/天），但历史原生 hour 根未被清除，导致库里 30m/60m 混口径，
    两机残留数量不同 → 60m MACD 不一致。此函数对该票删除全部 60m，
    再从当前 30m 重新聚合并写入，使口径统一为 4 根/天。
    """
    repo = repo or Min30Repo()
    if codes is None:
        from . import watchlist as wl
        codes = wl.load_watchlist()
    ok, fail, written = 0, 0, 0
    t0 = time.time()
    for code in codes:
        try:
            bars30 = repo.load_bars(code, "30m")
            if not bars30:
                # 无 30m 数据的票清空其 60m，避免残留
                with repo._lock:
                    conn = repo._connect()
                    try:
                        conn.execute(
                            "DELETE FROM stock_kline_min30 WHERE code=? AND period='60m'",
                            (code,))
                        conn.commit()
                    finally:
                        conn.close()
                ok += 1
                continue
            agg = ms.aggregate_60min(bars30)
            with repo._lock:
                conn = repo._connect()
                try:
                    conn.execute(
                        "DELETE FROM stock_kline_min30 WHERE code=? AND period='60m'",
                        (code,))
                    conn.commit()
                finally:
                    conn.close()
            if agg:
                written += repo.upsert_bars(code, agg, "60m")
            ok += 1
        except Exception as e:  # pragma: no cover
            logger.debug(f"[min30] rebuild60 {code} 失败: {str(e)[:80]}")
            fail += 1
    return {"codes_total": len(codes), "ok": ok, "fail": fail,
            "bars_written": written, "elapsed_s": round(time.time() - t0, 1),
            "rebuild_60m": True}


def _analyze_one(repo: Min30Repo, code: str, mopt: Optional[Dict] = None) -> Dict[str, Dict]:
    """对单票算 30min/60min MACD 摘要（各自读独立表，零HTTP）。数据不足返回空。

    W184：先剔除盘中未完结的最后一根 bar，再算 MACD；并启用粘合死区，
    消除临界抖动假交叉（TCL中环 +0.0025 即此类）。
    """
    out = {}
    now = datetime.now()
    for period in ("30m", "60m"):
        bars = repo.load_bars(code, period)
        bars = _drop_unclosed_bar(bars, now=now)
        if len(bars) < _MIN_BARS:
            continue
        closes = [b["close"] for b in bars if b.get("close") is not None]
        # W573：按 Web 配置选择判断口径（macd=原 DIF/DEA；ma=MA快线慢线交叉）
        if mopt is None:
            mopt = minute_cross_options()
        if mopt["mode"] == "ma":
            r = ma_cross(closes, fast=mopt["fast"], slow=mopt["slow"],
                         deadzone_rel=mopt["deadzone_rel"])
        else:
            r = macd(closes, deadzone_abs=_DEADZONE_ABS,
                     deadzone_rel=_DEADZONE_REL)
        out[period] = summarize(r)
    return out


def above_5week_ma(symbol: str, cfg: Optional[Dict] = None,
                   market_client=None) -> Optional[bool]:
    """判断最新价是否 > 5周均线（MA5周，最近5根周K收盘均值）。

    数据来源：日K多源退避（本地库最新）→ resample_bars('1w') 派生周K，
    避免直读 period='weekly' 的滞后表。返回 None 表示数据不足/异常。
    """
    try:
        if market_client is None:
            from ..adapters.market import MarketDataClient
            market_client = MarketDataClient(cfg or {})
        daily = market_client.fetch_bars(symbol, "1d")
        weekly = market_client.resample_bars(daily, "1w")
        closes = [b.close for b in weekly.bars if b.close is not None]
        if not closes:
            # 兜底：周K不足时直接用日K最后一根 vs 其自身 MA（近似）
            dcloses = [b.close for b in daily.bars if b.close is not None]
            if len(dcloses) < 5:
                return None
            return dcloses[-1] > (sum(dcloses[-5:]) / 5.0)
        if len(closes) < 5:
            return None
        ma5 = sum(closes[-5:]) / 5.0
        return closes[-1] > ma5
    except Exception as e:
        logger.debug(f"[ma5w] {symbol} 判定失败: {str(e)[:80]}")
        return None


def annotate_events(events: List[Dict], cfg: Optional[Dict] = None,
                    check_ma5w: bool = True) -> List[Dict]:
    """给事件附加 held（是否持仓）与 above_5w（是否站上5周均线）标记。

    只读一次 watchlist + 一次 market client，避免逐只重复开销；仅对金叉事件
    计算 5周均线（死叉分组不需要），无事件时零成本。
    """
    if not events:
        return events
    from . import watchlist as wl
    held = wl.load_held_map()
    # W192：一次读盘取分级，给事件附加 priority + tier（持仓/1/2/3/9 五挡）
    priority_map = wl.load_priority_map()
    mc = None
    if check_ma5w:
        try:
            from ..adapters.market import MarketDataClient
            mc = MarketDataClient(cfg or {})
        except Exception:
            mc = None
    for e in events:
        e["held"] = held.get(e["code"], False)
        e["priority"] = priority_map.get(e["code"], 9)
        e["tier"] = wl.tier_of(e["held"], e["priority"])
        e["above_5w"] = False
        if check_ma5w and mc is not None and e.get("to") == "金叉":
            e["above_5w"] = above_5week_ma(e["code"], cfg, market_client=mc) is True
    return events


def detect_crosses(repo: Optional[Min30Repo] = None,
                   codes: Optional[List[str]] = None,
                   first_run_all: bool = True,
                   cfg: Optional[Dict] = None,
                   annotate: bool = True) -> Dict:
    """检测 MACD 状态变更，返回变更事件（并更新状态表）。

    返回:
      events: [{code,name,freq,from,to,dif,dea,hist}] 仅状态翻转项
      first_run: 是否首次运行（状态表为空）
      detail: 各票当前状态摘要（供日志/调试）
    """
    repo = repo or Min30Repo()
    if codes is None:
        from . import watchlist as wl
        codes = wl.load_watchlist()
    # 首次判定：状态表无记录
    first_run = repo.stats().get("macd_states", 0) == 0
    now = datetime.now().strftime("%Y-%m-%d %H:%M:%S")
    mopt = minute_cross_options()  # W573：每轮读一次配置，避免逐票逐周期重复 IO
    events: List[Dict] = []
    detail: Dict[str, Dict] = {}
    name_cache: Dict[str, str] = {}

    for code in codes:
        try:
            states = _analyze_one(repo, code, mopt=mopt)
        except Exception as e:
            logger.debug(f"[macd] analyze {code} 失败: {str(e)[:80]}")
            continue
        for freq, summ in states.items():
            # W249：展示/状态表用 raw_state（真实 DIF/DEA 方向，不受粘合死区影响）；
            # 通知翻转门闩用 state（死区内=粘合，保留 W184 抑制临界抖动误报意图）。
            # 旧实现在 cur="粘合" 时 continue，导致状态表残留上一轮旧值（如宝新能源
            # 000690 30m 实际已死叉，表里却停在上午的金叉快照），报告读表即误显示。
            raw = summ.get("raw_state") or summ.get("state")
            cur = summ.get("state")  # 含「粘合」，供通知判断
            detail.setdefault(code, {})[freq] = raw
            prev = repo.get_state(code, freq)
            prev_state = (prev or {}).get("state")
            # W594：通知翻转基于「上一次死区外已确认状态」，而非状态表的 state(raw)。
            # W249 让状态表写 raw 供展示；粘合期 raw 提前翻转会污染状态表，
            # 之后真正走出死区时 prev_state==raw 会吞掉通知（603195.SH 60m 案例）。
            prev_notify = (prev or {}).get("notify_state") or prev_state
            notify_state = prev_notify
            # 通知：死区内（粘合）不上报翻转；死区外按真实方向判翻转
            if cur in ("金叉", "死叉") and raw in ("金叉", "死叉"):
                notify_state = raw
                if prev is None:
                    # 首次：全部上报当前状态
                    if first_run_all:
                        if code not in name_cache:
                            name_cache[code] = _name_of(code)
                        events.append({
                            "code": code, "name": name_cache[code], "freq": freq,
                            "from": "首次", "to": raw,
                            "dif": summ.get("dif"), "dea": summ.get("dea"),
                            "hist": summ.get("hist"), "ts": now,
                        })
                elif prev_notify != raw:
                    # 状态翻转：金叉↔死叉（相对上一次死区外已确认状态）
                    if code not in name_cache:
                        name_cache[code] = _name_of(code)
                    events.append({
                        "code": code, "name": name_cache[code], "freq": freq,
                        "from": prev_state, "to": raw,
                        "dif": summ.get("dif"), "dea": summ.get("dea"),
                        "hist": summ.get("hist"), "ts": now,
                    })
            # 状态表每轮都写（含粘合→raw_state），杜绝陈旧快照；
            # notify_state 单独保留已确认状态，供下一轮通知翻转比对。
            repo.put_state(code, freq,
                           {**summ, "state": raw, "notify_state": notify_state}, now)
    if annotate:
        annotate_events(events, cfg=cfg)
    return {"events": events, "first_run": first_run, "detail": detail,
            "codes": len(codes)}


def format_notification(events: List[Dict], first_run: bool = False,
                        max_lines: int = 60) -> str:
    """把变更事件格式化为飞书文本（W192：五档为一级 + 档内细分）。

    一级分组（从高到低，共五挡）：
      持仓股 → 优先级1 → 优先级2 → 优先级3 → 默认9
      （持仓恒为最高挡；priority 仅对非持仓股生效，缺省 9）
    每挡内部保留信号细分：死叉 / 60分钟金叉 / 30分钟金叉；
    站上5周均线的强势股在金叉行加 🔥 标记（不再单列一组）。

    首次基线（first_run）沿用旧的两段式（金叉/死叉汇总），不分组，
    避免首次数百条时分组标题杂乱。
    """
    if not events:
        return ""
    lines = []
    if first_run:
        lines.append("【MACD监控·首次基线】自选股当前金叉/死叉状态（后续仅报变更）")
    else:
        lines.append("【MACD金叉/死叉变更】")
    lines.append(f"时间 {datetime.now().strftime('%Y-%m-%d %H:%M')}　共 {len(events)} 条")

    if first_run:
        golden = [e for e in events if e["to"] == "金叉"]
        death = [e for e in events if e["to"] == "死叉"]
        shown = 0

        def _section(group, label):
            nonlocal shown
            if not group:
                return
            lines.append(f"\n{label}（{len(group)} 条）：")
            n = 0
            for e in group:
                if shown >= max_lines:
                    lines.append(f"  … 本类另有 {len(group) - n} 条未展开")
                    break
                tag = f"{e['name']} " if e.get("name") else ""
                fr = f"（原{e['from']}）" if e.get("from") not in (None, "首次") else ""
                lines.append(f"  · {tag}{e['code']} {e['freq']} DIF={e['dif']} DEA={e['dea']}{fr}")
                shown += 1
                n += 1
            lines.append(f"  （本类展示 {n}/{len(group)} 条）")

        _section(golden, "🟢 金叉")
        _section(death, "🔴 死叉")
        return "\n".join(lines)

    # 非首次：五档为一级（持仓 > 1 > 2 > 3 > 9），档内按信号细分（W192）
    held = lambda e: bool(e.get("held"))
    golden = lambda e: e["to"] == "金叉"
    death = lambda e: e["to"] == "死叉"
    f30 = lambda e: e["freq"] == "30m"
    f60 = lambda e: e["freq"] == "60m"

    # 五挡顺序与文案（tier 缺省回退 P9，兼容未 annotate 的直接调用）
    _tiers = [
        ("held", "⭐ 持仓股（最高优先级）"),
        ("P1", "🔴 优先级1"),
        ("P2", "🟠 优先级2"),
        ("P3", "🟡 优先级3"),
        ("P9", "⚪ 默认（优先级9）"),
    ]

    def e_tier(e):
        t = e.get("tier")
        if t in {k for k, _ in _tiers}:
            return t
        if e.get("held"):
            return "held"
        return {1: "P1", 2: "P2", 3: "P3"}.get(e.get("priority", 9), "P9")

    shown = 0

    def _section(group, label):
        nonlocal shown
        if not group:
            return
        lines.append(f"\n{label}（{len(group)} 条）：")
        n = 0
        for e in group:
            if shown >= max_lines:
                lines.append(f"  … 本类另有 {len(group) - n} 条未展开")
                break
            tag = f"{e['name']} " if e.get("name") else ""
            fr = f"（原{e['from']}）" if e.get("from") not in (None, "首次") else ""
            strong = " 🔥强势" if (e.get("above_5w") and golden(e) and f60(e)) else ""
            lines.append(f"  · {tag}{e['code']} {e['freq']} DIF={e['dif']} DEA={e['dea']}{fr}{strong}")
            shown += 1
            n += 1
        lines.append(f"  （本类展示 {n}/{len(group)} 条）")

    # 每个挡位一个大标题，内部保留 死叉 / 60分钟金叉 / 30分钟金叉 细分
    for tier_key, tier_label in _tiers:
        bucket = [e for e in events if e_tier(e) == tier_key]
        if not bucket:
            continue
        lines.append(f"\n━━ {tier_label}（共 {len(bucket)} 条）━━")
        _section([e for e in bucket if death(e)], "🔴 死叉")
        _section([e for e in bucket if golden(e) and f60(e)], "🟢 60分钟金叉")
        _section([e for e in bucket if golden(e) and f30(e)], "🟢 30分钟金叉")
    return "\n".join(lines)


def send_notification(text: str, target: Optional[str] = None) -> bool:
    """通过 MACD 专用飞书机器人发送（W191），不再依赖 Hermes。

    target 参数保留兼容旧调用。W148：前缀带服务器标识，多机部署时
    一眼分辨通知来自哪台（O1/O2/ZZ/ALT/O3）。
    """
    from .feishu import server_name as _server_name
    _tag = "均线MA" if ("MA口径" in text or "均线" in text) else "MACD"
    return _feishu_send(text, prefix=f"[CZSC-MI {_tag} · {_server_name()}]\n",
                        channel="macd")


def run_once(sync_first: bool = True) -> Dict:
    """一次完整流程：同步自选 → 检测变更 → 通知（有变更才发）。"""
    repo = Min30Repo()
    result: Dict = {}
    if sync_first:
        result["sync"] = sync_watchlist_min30(repo)
    det = detect_crosses(repo, cfg=None)
    result["first_run"] = det["first_run"]
    result["events"] = det["events"]
    result["event_count"] = len(det["events"])
    if det["events"]:
        text = format_notification(det["events"], det["first_run"])
        result["notified"] = send_notification(text)
    else:
        result["notified"] = False
    return result

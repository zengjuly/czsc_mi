"""mystery.adapters.market — 多源行情 + 缓存（统一出口 BarSeries）。

取数顺序：本地库未过期 → ths_official(MarketDB本地+fuyao) → tdx_api → tdx_local。
在线源（ths_official/tdx_api/tdx_local）命中后自动回写 SQLite 缓存，
保证"不论哪个入口更新过行情，后面不重复获取"。
指数：DB 优先（允许 3 天滞后，通达信本地未同步属正常）→ ths → tdx_local。
周/月：日 K 重采样（resample_engine: mystery，口径与旧仓 kline_resampler 一致）。
"""
from __future__ import annotations

import logging
import os
import threading
import time
from typing import Dict, List, Optional, Tuple

import pandas as pd

# W597: 宽基指数清单从 services/index_analysis.py 迁入外部源客户端，
# 供 sync.py 使用，避免为 8 行常量拉入整套 Python 分析实现。
MAJOR_INDEXES: Tuple[Tuple[str, str], ...] = (
    ("上证指数", "000001.SH"),
    ("深证成指", "399001.SZ"),
    ("创业板指", "399006.SZ"),
    ("沪深300", "000300.SH"),
    ("上证50", "000016.SH"),
    ("中证500", "000905.SH"),
    ("科创50", "000688.SH"),
    ("中证1000", "000852.SH"),
)



from ..core.models import Bar, BarSeries
from . import codes as _codes
from .tdx_api import TdxApiClient
from .tdx_local import TdxLocalClient
from .ths import ThsClient
from ..store.db import MysteryDB, to_cn_columns
from ..store._repos._base import unwrap_sqlite

logger = logging.getLogger(__name__)

_PERIOD = {'1d': 'daily', '1w': 'weekly', '1M': 'monthly'}

_AGG = {'开盘价': 'first', '最高价': 'max', '最低价': 'min', '收盘价': 'last',
        '成交量': 'sum', '成交额': 'sum', '换手率': 'sum'}
_RULE = {'1w': 'W-FRI', '1M': 'ME'}
_MIN_BARS = {'1w': 3, '1M': 10}


class MarketDataClient:
    """多源行情客户端（统一出口 BarSeries）。"""

    def __init__(self, cfg: Optional[Dict] = None):
        self.cfg = cfg or {}
        # W94/D：历史回放截止日（YYYY-MM-DD）。cfg 显式注入优先，env 兜底
        # （供 systemd-run 独立进程 / Web 未来扩展）。设置后所有 K 线读取
        # 只看到该日及之前，杜绝未来函数；绝不联网补数、绝不回写缓存。
        _aof = (self.cfg.get('as_of')
                or os.environ.get('MYSTERY_AS_OF') or '').strip()
        self.as_of = _aof[:10] if _aof else ''
        ds = self.cfg.get('data_source') or {}
        self.adjust = _codes.normalize_adjust(ds.get('adjust', 'qfq'))
        self.db = MysteryDB(db_path=self.cfg.get('db_path') or None)
        self.ths = ThsClient(self.cfg)
        self.tdx_api = TdxApiClient(self.cfg)
        self.tdx_local = TdxLocalClient(self.cfg)
        # 在线源命中计数（观测"是否还在重复在线拉取"）
        self.fetch_stats = {'db': 0, 'duckdb': 0, 'ths_official': 0,
                            'tdx_api': 0, 'tdx_local': 0, 'cache_write': 0}
        # _freshness_ref 会话级 memo（10s）：扫描逐股调用时避免重复查日历/探针
        self._ref_cache: Dict[str, Optional[str]] = {}
        self._ref_ts = 0.0
        self._ref_lock = threading.Lock()
        # 全源皆空负缓存（W41 起 10min）：不存在的票/停牌无数据票，同进程不重复探测
        self._empty_cache: Dict[str, float] = {}
        # W41：30min→10min。源抖动把有票的票误标空的中毒窗口减半；
        # 全市场扫描空票探测成本可接受（进程会话级，重扫自然重来）。
        self._EMPTY_TTL = 600
        # 指数会话级缓存（W12）：daily/扫描 86 只逐股调 build_market_context，
        # 每次都完整走 fetch_index 降级链 ~1.3s；同进程共享一次结果。
        # 线程安全：daily 用 ThreadPoolExecutor 并发调 fetch_bars。
        self._index_cache: Dict[str, BarSeries] = {}
        self._index_lock = threading.Lock()
        # W176: akshare 实时换手率补齐会话缓存（成功票当日不重复拉），
        # 与 baostock 历史回填互补：回填覆盖存量，此路径补最新交易日。
        self._turn_ak_cache: Dict[str, float] = {}
        self._turn_ak_lock = threading.Lock()
        self._turn_ak_enabled = os.environ.get(
            'MYSTERY_TURNOVER_AKSHARE', '1').strip() not in ('0', 'false', 'no')

    # ---------------- W94/D：历史回放 as_of 上限 ----------------
    def _clamp_end(self, end: Optional[str]) -> Optional[str]:
        """把 K 线读取上界钳到 as_of（回放时），普通模式原样返回。

        ``None``（未指定上界）在回放模式也要被设为 as_of，否则会读到
        as_of 之后的数据；显式 end 早于 as_of 时保留（尊重调用方切片）。
        """
        if not self.as_of:
            return end
        if end is None or str(end)[:10] > self.as_of:
            return self.as_of
        return end

    # ---------------- W176: akshare 实时换手率补齐 ----------------
    def _ensure_turnover_akshare(self, internal: str, df: pd.DataFrame) -> pd.DataFrame:
        """日线换手率全空时用 akshare(东财) 拉真值补齐并回写 SQLite。

        背景：ths/tdx/DuckDB 均无换手率（DuckDB turnover 实为成交额），
        O3 库近月 turn 全 NULL。baostock 回填脚本补存量历史，本路径补
        最新交易日并持久化，形成双保险。失败静默降级，绝不抛给主流程。
        """
        if df is None or df.empty or self.as_of or not self._turn_ak_enabled:
            return df
        # 兼容中文列（DuckDB/ths 分支）与英文列（SQLite 分支）
        dt_col = 'date' if 'date' in df.columns else ('日期' if '日期' in df.columns else None)
        if dt_col is None:
            return df
        if '换手率' not in df.columns:
            # DuckDB 分支不返回换手率列（turnover 实为成交额被丢弃），
            # 这里补一个全空列，让后续 akshare 补齐路径照常工作。
            df = df.copy()
            df['换手率'] = None
        # 已有有效换手率（>50% 非空）则不触发网络
        valid = df['换手率'].notna()
        try:
            valid = valid & (df['换手率'].astype(float) > 0)
        except Exception:
            pass
        if valid.sum() >= max(1, int(len(df) * 0.5)):
            return df
        # 仅个股（600150.SH / 000001.SZ / 8xxxxx.BJ），跳过指数与非标代码
        num, _, suf = internal.partition('.')
        if not (num.isdigit() and len(num) == 6
                and suf.upper() in ('SH', 'SZ', 'BJ')):
            return df
        now = time.time()
        with self._turn_ak_lock:
            last = self._turn_ak_cache.get(internal, 0)
            if now - last < 1800:  # 30min 内成功拉过则跳过
                return df
        try:
            import akshare as ak
            dts = pd.to_datetime(df[dt_col].astype(str)).dt.strftime('%Y-%m-%d')
            d0, d1 = str(dts.min())[:10], str(dts.max())[:10]
            raw = ak.stock_zh_a_hist_em(
                symbol=num, period='daily',
                start_date=d0.replace('-', ''), end_date=d1.replace('-', ''),
                adjust='')
            if raw is None or raw.empty or '换手率' not in raw.columns:
                return df
            tmap = dict(zip(
                pd.to_datetime(raw['日期'].astype(str)).dt.strftime('%Y-%m-%d'),
                pd.to_numeric(raw['换手率'], errors='coerce')))
            mapped = dts.map(tmap)
            out = df.copy()
            out['换手率'] = out['换手率'].where(out['换手率'].notna(), mapped)
            filled = int(out['换手率'].notna().sum())
            if filled == 0:
                return df
            # 持久化：只 UPDATE turn 列，绝不碰 OHLCV（复用 upsert_kline 会
            # 用 None 覆盖其它列，故这里用精确 UPDATE ... WHERE code+date+period）
            try:
                db_code = _codes.db_code_of(internal)
                conn = self.db._connect()
                try:
                    pairs = [(float(t), str(d)[:10]) for d, t in zip(dts, mapped)
                             if pd.notna(t) and float(t) > 0]
                    if pairs:
                        conn.executemany(
                            "UPDATE stock_kline_data SET turn=?,turn_source='akshare_em' "
                            "WHERE code=? AND date=? AND period='daily' AND (turn IS NULL OR turn=0)",
                            [(t, db_code, d) for t, d in pairs])
                        conn.commit()
                finally:
                    conn.close()
            except Exception as _e:  # noqa: BLE001 回写失败不影响本次返回
                logger.debug(f"[ak换手] 回写SQLite失败 {internal}: {str(_e)[:60]}")
            with self._turn_ak_lock:
                self._turn_ak_cache[internal] = now
            logger.info(f"[ak换手] {internal} 补齐 {filled}/{len(out)} 根")
            return out
        except Exception as e:  # noqa: BLE001 外部接口失败静默降级
            logger.debug(f"[ak换手] {internal} 失败: {type(e).__name__} {str(e)[:60]}")
            return df

    # ---------------- 主入口 ----------------
    def fetch_bars(self, symbol: str, freq: str = "1d",
                   start: Optional[str] = None,
                   end: Optional[str] = None) -> BarSeries:
        """统一出口：本地库未过期 → ths_official → tdx_api → tdx_local。

        W94/D：回放模式下把 end 钳到 as_of，并短路在线降级链（见
        ``_fetch_daily``）——只读本地历史库，绝不联网补数/回写未来数据。
        """
        internal = _codes.normalize_symbol(symbol)
        freq = _codes.normalize_freq(freq)
        end = self._clamp_end(end)
        # 周/月：日 K 重采样（一期统一口径，与旧仓 prefer_resample=true 一致）
        if freq != '1d':
            daily = self.fetch_bars(internal, '1d', start, end)
            return self.resample_bars(daily, freq)
        df, source = self._fetch_daily(internal, start, end)
        if df is None or df.empty:
            return BarSeries(symbol=internal, freq=freq, adjust=self.adjust, source='')
        df = _slice(df, start, end)
        df = self._ensure_turnover_akshare(internal, df)
        return _df_to_series(df, internal, freq, self.adjust, source)

    def resample_bars(self, daily: "BarSeries", freq: str) -> "BarSeries":
        """由日 K BarSeries 直接重采样出周/月 BarSeries（不重复读库）。

        analyze_one_stock 已取日 K，周/月从同一份数据派生，省一次全量读库
        + 重采样（W15，实测每只约省 0.3s）。口径与 fetch_bars('1w'/'1M')
        完全一致（同一 resample 纯函数 + 同一 source 标记）。
        """
        freq = _codes.normalize_freq(freq)
        if freq == '1d':
            return daily
        if not daily.bars:
            return BarSeries(symbol=daily.symbol, freq=freq,
                             adjust=self.adjust, source='')
        df = resample(self.to_df(daily), freq)
        return _df_to_series(df, daily.symbol, freq, self.adjust,
                             f"{daily.source}:resample")

    def _fetch_sector_as_daily(self, internal: str, start: Optional[str],
                               end: Optional[str]) -> Optional[pd.DataFrame]:
        """W576：把板块/指数代码从 sector_kline 读成个股同构的日K(中文列)。

        仅对“本地个股源皆空”的代码调用，普通个股在 sector_kline 查不到 → 立即
        返回 None（一次 SQLite 索引查询，开销可忽略）。兼容库内多种板块码格式：
        tdx_880418 / ths_881105 / ths_884252 / 裸 880418。命中后统一 rename 成
        `_df_to_series` 期望的中文列（日期/开盘价/收盘价…），并按需 start/end 截断。
        """
        digits = internal.split('.')[0]
        try:
            conn = self.db._connect()
            try:
                # 一次查全候选码（tdx_880418 / ths_881105 / 裸 880418），按日期升序
                candidates = (f"tdx_{digits}", f"ths_{digits}", digits)
                ph = ",".join("?" for _ in candidates)
                sql = (f"SELECT trade_date, open, high, low, close, volume, amount "
                       f"FROM sector_kline WHERE sector_code IN ({ph}) ")
                params = list(candidates)
                if start:
                    sql += "AND trade_date >= ? "
                    params.append(str(start)[:10])
                if end:
                    sql += "AND trade_date <= ? "
                    params.append(str(end)[:10])
                sql += "ORDER BY trade_date ASC"
                df = pd.read_sql_query(sql, unwrap_sqlite(conn), params=params)
            finally:
                conn.close()
        except Exception:
            return None
        if df is None or df.empty:
            return None
        return df.rename(columns={
            'trade_date': '日期', 'open': '开盘价', 'high': '最高价',
            'low': '最低价', 'close': '收盘价', 'volume': '成交量',
            'amount': '成交额'})

    def _fetch_daily(self, internal: str, start: Optional[str],
                     end: Optional[str]):
        """日K多源退避（返回 (df, source)）。

        优先级：SQLite → DuckDB(v_daily_qfq) → ths_official(fuyao在线) → tdx_api → tdx_local。
        SQLite 过期时优先 DuckDB，避免走在线降级链。
        在线命中自动回写 SQLite（_cache_online_bars）。
        全源皆空的票进会话级负缓存（_empty_cache）：同进程不重复探测。
        """
        db_code = _codes.db_code_of(internal)

        # 负缓存命中：此前全源皆空，直接返回（避免每次扫描重复走整条降级链）
        now = time.time()
        with self._ref_lock:
            hit = self._empty_cache.get(internal)
            if hit and now - hit < self._EMPTY_TTL:
                return None, ''

        # W94/D 回放：只用本地历史库（SQLite / DuckDB，后者禁止回写），
        # 绝不走 ths/tdx 在线降级链 —— 在线源返回的是「到今天」的数据，
        # 即使 _slice 截断也会经 _cache_online_bars 回写生产库造成污染。
        if self.as_of:
            df = self.db.load_kline(db_code, 'daily', start, end)
            if df is not None and not df.empty:
                self.fetch_stats['db'] += 1
                return to_cn_columns(df), 'db'
            duck = self._fetch_from_duckdb(internal, start, end,
                                           cache_to_sqlite=False)
            if duck is not None and not duck.empty:
                return to_cn_columns(duck), 'db'
            return None, ''

        df = self.db.load_kline(db_code, 'daily', start, end)
        ref = self._freshness_ref(internal) if (df is not None and not df.empty) \
            else None

        # SQLite 未过期 → 直接用
        if df is not None and not df.empty:
            db_last = str(df['date'].max())[:10]
            if not (ref and db_last < ref):
                self.fetch_stats['db'] += 1
                return to_cn_columns(df), 'db'
            # SQLite 过期 → 优先 DuckDB（_fetch_from_duckdb 内部自动缓存到 SQLite）
            logger.info(f"[db→DuckDB] {internal} SQLite过期({db_last}<{ref})，尝试DuckDB")
            duckdb_df = self._fetch_from_duckdb(internal, start, end, cache_to_sqlite=True)
            if duckdb_df is not None and not duckdb_df.empty:
                return to_cn_columns(duckdb_df), 'db'
            logger.warning(f"[DuckDB→降级] {internal} DuckDB无数据，切 ths_official")

        # SQLite 为空 → 也先查 DuckDB（_fetch_from_duckdb 内部自动缓存到 SQLite）
        if df is None or df.empty:
            duckdb_df = self._fetch_from_duckdb(internal, start, end, cache_to_sqlite=True)
            if duckdb_df is not None and not duckdb_df.empty:
                return to_cn_columns(duckdb_df), 'db'

        # W576：板块/指数回退——个股池里可能混入板块(880/881/884/885/tdx_*)、
        # 指数(399/000/999)代码，它们不在 stock_kline_data/DuckDB，而在
        # sector_kline（或宽基指数表）。这里在所有本地个股源皆空时回退查
        # sector_kline，命中即返回中文列 df，使 analyze_one_stock 无需改动
        # 即可对板块/指数做完整分析（进评分/Top8/Excel）。查不到返回 None，
        # 继续走原有在线降级链——对普通个股仅多一次极廉价的 SQLite 索引查询。
        sector_df = self._fetch_sector_as_daily(internal, start, end)
        if sector_df is not None and not sector_df.empty:
            self.fetch_stats['db'] += 1
            return sector_df, 'sector_kline'

        # 板块/指数也没有 → 走在线（ths_official / tdx_api / tdx_local）
        # 在线命中后回写 SQLite 缓存：下次直接命中本地，不再重复在线拉取
        try:
            raw = self.ths.get_daily(internal, start, end)
            if raw is not None and not raw.empty:
                raw_last = str(raw['日期'].max())[:10]
                if not (ref and raw_last < ref):
                    self.fetch_stats['ths_official'] += 1
                    self._cache_online_bars(internal, raw, 'ths_official')
                    return raw, 'ths_official'
                logger.warning(
                    f"[ths_official] {internal} 返回数据落后({raw_last}<{ref})，"
                    f"继续尝试 tdx_api/tdx_local")
            else:
                logger.warning(f"[ths_official→降级] {internal} 返回空，切 tdx_api")
        except Exception as e:
            logger.warning(f"[ths_official→降级] {internal} 异常 {type(e).__name__}: {str(e)[:60]}，切 tdx_api")
        # 3. tdx_api（W2-A：本地 tdx-api 容器，带交易所前缀、价格×1000 还原）
        try:
            raw = self.tdx_api.get_daily(internal, start, end)
            if raw is not None and not raw.empty:
                self.fetch_stats['tdx_api'] += 1
                self._cache_online_bars(internal, raw, 'tdx_api')
                return raw, 'tdx_api'
            logger.warning(f"[tdx_api→降级] {internal} 返回空，切 tdx_local")
        except Exception as e:
            logger.warning(f"[tdx_api→降级] {internal} 异常 {type(e).__name__}: {str(e)[:60]}，切 tdx_local")
        # 4. tdx_local
        try:
            raw = self.tdx_local.get_daily(internal, start, end)
            if raw is not None and not raw.empty:
                self.fetch_stats['tdx_local'] += 1
                self._cache_online_bars(internal, raw, 'tdx_local')
                return raw, 'tdx_local'
            logger.warning(f"[tdx_local→降级] {internal} 返回空")
        except Exception as e:
            logger.warning(f"[tdx_local→降级] {internal} 异常 {type(e).__name__}: {str(e)[:60]}")
        # 全源皆空 → 负缓存（30min 内不再重复探测）
        with self._ref_lock:
            self._empty_cache[internal] = time.time()
        logger.info(f"[全源为空] {internal} 进入负缓存（30min）")
        return None, ''

    def _cache_online_bars(self, internal: str, raw: pd.DataFrame,
                           source: str) -> None:
        """在线源（ths_official/tdx_api/tdx_local）命中后回写 SQLite 缓存。

        upsert 幂等；turn/pctChg 用 COALESCE 不覆盖库内旧值。
        tdx_api 的 日期 列可能是 datetime——统一转 YYYY-MM-DD 字符串再写。
        失败只 debug，不影响本次返回。
        """
        # W94/D：回放绝不回写生产库（双保险，在线链已短路，这里再兜一层）
        if self.as_of:
            return
        self.fetch_stats[source] = self.fetch_stats.get(source, 0) + 1
        try:
            raw = raw.copy()
            if '日期' in raw.columns:
                raw['日期'] = pd.to_datetime(raw['日期']).dt.strftime('%Y-%m-%d')
            # W185-A：盘中在线源可能返回当日未完结快照（tdx 实时 bar、fuyao
            # 盘中快照），写入 SQLite 会固化成"已最新"污染后续分析。落库前
            # 统一剔除当日 bar；W185-C 收盘任务会用定稿数据补回。
            from .calendar import drop_unclosed_daily
            raw = drop_unclosed_daily(raw)
            if raw is None or raw.empty:
                logger.debug(f"[在线→SQLite] {internal}({source}) 盘中当日bar已剔除，跳过写入")
                return
            db_code = _codes.db_code_of(internal)
            self.db.upsert_kline(raw, db_code, 'daily')
            self.fetch_stats['cache_write'] += 1
            logger.info(f"[在线→SQLite] {internal}({source}) 缓存至 "
                        f"{str(raw['日期'].max())[:10]}")
        except Exception as e:
            logger.debug(f"[在线→SQLite] {internal} 回写失败: {str(e)[:80]}")

    def _fetch_from_duckdb(self, internal: str, start: Optional[str],
                           end: Optional[str], cache_to_sqlite: bool = True):
        """从 DuckDB (v_daily_qfq 前复权视图) 读取日K数据。

        返回英文列 DataFrame（date/open/high/low/close/volume/amount），失败返回 None。
        cache_to_sqlite=True 时自动写入 SQLite 缓存。
        """
        if not self.ths.marketdb_path or not os.path.exists(self.ths.marketdb_path):
            return None
        try:
            import duckdb
            from .codes import normalize_symbol, db_code_of
            # internal: 600519.SH → DuckDB thscode 也是 600519.SH
            thscode = normalize_symbol(internal)
            conn = duckdb.connect(self.ths.marketdb_path, read_only=True)
            try:
                sql = ("SELECT thscode, date, open, high, low, close, volume, turnover "
                       "FROM v_daily_qfq WHERE thscode = ?")
                params = [thscode]
                if start:
                    sql += " AND date >= ?"
                    params.append(start)
                if end:
                    sql += " AND date <= ?"
                    params.append(end)
                sql += " ORDER BY date ASC"
                df = conn.execute(sql, params).fetchdf()
                if df is not None and not df.empty:
                    self.fetch_stats['duckdb'] += 1
                    # 重命名列：turnover → amount，保留英文列
                    df = df.rename(columns={'turnover': 'amount'})
                    # 只保留需要的列
                    keep_cols = ['date', 'open', 'high', 'low', 'close', 'volume', 'amount']
                    result = df[[c for c in keep_cols if c in df.columns]]
                    
                    # 自动写入 SQLite 缓存（W185-A：盘中剔除当日未完结 bar）
                    if cache_to_sqlite:
                        try:
                            from .calendar import drop_unclosed_daily
                            to_write = drop_unclosed_daily(result)
                            if to_write is not None and not to_write.empty:
                                db_code = db_code_of(internal)
                                self.db.upsert_kline(to_write, db_code, 'daily')
                                dk_last = str(to_write['date'].max())[:10]
                                logger.info(f"[DuckDB→SQLite] {internal} 缓存到 {dk_last}")
                        except Exception as e:
                            logger.debug(f"[DuckDB→SQLite] 写入失败: {str(e)[:60]}")
                    
                    return result
            finally:
                conn.close()
        except Exception as e:
            logger.debug(f"[DuckDB] {internal} 读取失败: {str(e)[:80]}")
        return None

    def _freshness_ref(self, internal: str) -> Optional[str]:
        """新鲜度参照：在线交易日历最新交易日 → MarketDB → .day 文件。

        会话级 memo（10s）：全市场扫描逐股调用时只查一次，避免重复日历/探针开销。
        W94/D：回放模式直接以 as_of 为参照，避免「as_of < 今天」被判过期
        而误触在线补数（那会引入未来数据并回写生产库）。
        """
        if self.as_of:
            return self.as_of
        now = time.time()
        with self._ref_lock:
            if self._ref_ts and now - self._ref_ts < 10 and self._ref_cache:
                return self._ref_cache.get(internal, self._ref_cache.get('__global__'))
        try:
            from .calendar import get_latest_trade_date
            latest = get_latest_trade_date()
        except Exception as e:
            logger.debug(f"交易日历获取失败: {str(e)[:60]}")
            latest = None
        if latest is None:
            latest = self.ths.probe_last_date(internal) \
                or self.tdx_local.last_date_of(internal)
        with self._ref_lock:
            self._ref_cache = {'__global__': latest}
            self._ref_ts = now
        return latest

    def fetch_index(self, code: str, freq: str = "1d",
                    start: Optional[str] = None,
                    end: Optional[str] = None) -> BarSeries:
        """指数：会话级缓存（W12）→ DB 优先（允许 3 天滞后）→ ths → tdx_local。

        W94/D：回放模式把 end 钳到 as_of；因 start/end 非 None 会自然跳过
        会话级 _index_cache（避免回放结果污染正常模式的共享缓存）。
        """
        internal = _codes.normalize_symbol(code)
        freq = _codes.normalize_freq(freq)
        end = self._clamp_end(end)
        # 会话级缓存：daily 逐股分析共用同一指数序列，只走一次降级链。
        # 仅在无 start/end 切片时缓存（切片请求语义不同，不适用共享）。
        if start is None and end is None:
            with self._index_lock:
                cached = self._index_cache.get(f"{internal}::{freq}")
            if cached is not None:
                return cached
        series = self._fetch_index_uncached(internal, freq, start, end)
        if start is None and end is None and series.bars:
            with self._index_lock:
                self._index_cache[f"{internal}::{freq}"] = series
        return series

    def _fetch_index_uncached(self, internal: str, freq: str,
                              start: Optional[str],
                              end: Optional[str]) -> BarSeries:
        if freq != '1d':
            daily = self.fetch_index(internal, '1d', start, end)
            if not daily.bars:
                return BarSeries(symbol=internal, freq=freq, adjust=self.adjust, source='')
            df = resample(self.to_df(daily), freq)
            return _df_to_series(df, internal, freq, self.adjust,
                                 f"{daily.source}:resample")
        db_code = _codes.db_code_of(internal)
        df = self.db.load_kline(db_code, 'daily', start, end)
        source = 'db'
        # W94/D 回放：指数同样只读本地库，绝不联网补数/回写（否则取到
        # 「到今天」的指数，大盘腿会用到未来数据，回放彻底失真）。
        if self.as_of:
            if df is not None and not df.empty:
                return _df_to_series(to_cn_columns(df), internal, freq,
                                     self.adjust, source)
            return BarSeries(symbol=internal, freq=freq,
                             adjust=self.adjust, source='')
        if df is not None and not df.empty:
            db_last = str(df['date'].max())[:10]
            ref = self._freshness_ref(internal)
            # 指数豁免严格新鲜度：本地文件滞后 1-3 天属正常（通达信未同步）
            lag_ok = True
            if ref:
                try:
                    from datetime import datetime, timedelta
                    thr = datetime.strptime(ref, '%Y-%m-%d') - timedelta(days=3)
                    lag_ok = db_last >= thr.strftime('%Y-%m-%d')
                except Exception:
                    lag_ok = True
            if lag_ok:
                return _df_to_series(to_cn_columns(df), internal, freq,
                                     self.adjust, source)
        try:
            # W12: 指数走 index-historical 专用接口（prices-historical 对
            # 指数代码返回空，曾每天逐票白等 0.8s 后降级 tdx_local）
            raw = self.ths.get_index_daily(internal, start, end)
            if raw is not None and not raw.empty:
                # 指数也落库（含 resample 用的日K基底），后续直接命中本地
                self._cache_online_bars(internal, raw, 'ths_official')
                return _df_to_series(raw, internal, freq, self.adjust, 'ths_official')
        except Exception as e:
            logger.debug(f"[ths] 指数 {internal} 失败: {str(e)[:60]}")
        try:
            raw = self.tdx_local.get_daily(internal, start, end)
            if raw is not None and not raw.empty:
                self._cache_online_bars(internal, raw, 'tdx_local')
                return _df_to_series(raw, internal, freq, self.adjust, 'tdx_local')
        except Exception as e:
            logger.debug(f"[tdx_local] 指数 {internal} 失败: {str(e)[:60]}")
        if df is not None and not df.empty:
            return _df_to_series(to_cn_columns(df), internal, freq, self.adjust, 'db')
        return BarSeries(symbol=internal, freq=freq, adjust=self.adjust, source='')

    def fetch_stock_list(self) -> List[Dict]:
        """[{code, name}]，ths_official 优先，本地缓存兜底。"""
        try:
            lst = self.ths.get_stock_list()
            if lst:
                return lst
        except Exception as e:
            logger.debug(f"[ths] 证券列表失败，走本地库: {str(e)[:60]}")
        return self.db.get_stock_list()

    def to_df(self, series: BarSeries) -> pd.DataFrame:
        """BarSeries → DataFrame（中文列，供 core 规则消费）。"""
        rows = [{'日期': str(b.dt)[:10], '开盘价': b.open, '最高价': b.high,
                 '最低价': b.low, '收盘价': b.close, '成交量': b.volume,
                 '成交额': b.amount, '换手率': b.turnover, '涨跌幅': b.pct_chg}
                for b in series.bars]
        return pd.DataFrame(rows)


def _slice(df: pd.DataFrame, start_date: Optional[str],
           end_date: Optional[str]) -> pd.DataFrame:
    if start_date:
        df = df[df['日期'].astype(str) >= str(start_date)]
    if end_date:
        df = df[df['日期'].astype(str) <= str(end_date)]
    return df.reset_index(drop=True)


def _df_to_series(df: pd.DataFrame, symbol: str, freq: str, adjust: str,
                  source: str) -> BarSeries:
    """中文列 DataFrame → BarSeries（容忍 日期/收盘价 列缺失）。

    列一次性提取为 Python list 再 zip 组装（比 iterrows 快约 10 倍——
    全市场扫描时这里曾是最大单体开销，实测 0.67s/只 → ~0.03s/只）。
    """
    dt_col = '日期' if '日期' in df.columns else ('date' if 'date' in df.columns else None)
    c_col = '收盘价' if '收盘价' in df.columns else ('close' if 'close' in df.columns else None)
    if dt_col is None or c_col is None:
        return BarSeries(symbol=symbol, freq=freq, adjust=adjust, source=source)

    def _col(cn: str, en: str) -> List:
        for c in (cn, en):
            if c in df.columns:
                return df[c].tolist()
        return [None] * len(df)

    dts = [str(d)[:10] for d in df[dt_col].tolist()]
    closes = df[c_col].tolist()
    opens = _col('开盘价', 'open')
    highs = _col('最高价', 'high')
    lows = _col('最低价', 'low')
    volumes = _col('成交量', 'volume')
    amounts = _col('成交额', 'amount')
    turnovers = _col('换手率', 'turn')
    pcts = _col('涨跌幅', 'pctChg')
    # W41 #4：OHLC 任一缺失（NaN/非数值）→ 丢弃该根，禁止 _num 填 0 带歪
    # 均线/年线滤网/缠论（0 价 K 线会把 MA250 直接拉穿）。volume/amount/
    # pct 缺失填 0 无碍（停牌行本就 0 量）。生产库实测 close NULL/0=0 行，
    # 本改动是对在线源（ths/tdx 偶发 NaN 行）的纯加固，零现库漂移。
    def _f(v):
        try:
            f = float(v)
            return None if pd.isna(f) else f
        except (TypeError, ValueError):
            return None
    kept, dropped = [], 0
    for d, o, h, l, cl, v, a, t, p in zip(
            dts, opens, highs, lows, closes, volumes, amounts, turnovers, pcts):
        fo, fh, fl, fc = _f(o), _f(h), _f(l), _f(cl)
        if fo is None or fh is None or fl is None or fc is None:
            dropped += 1
            continue
        kept.append(Bar(dt=d, open=fo, high=fh, low=fl, close=fc,
                        volume=_num(v), amount=_num(a),
                        turnover=_turn_opt(t), pct_chg=_num(p)))
    if dropped:
        logger.warning(f"[{symbol} {freq}] 丢弃 OHLC 缺失 K 线 {dropped} 根")
    return BarSeries(symbol=symbol, freq=freq, adjust=adjust, bars=kept, source=source)


def _turn_opt(v) -> Optional[float]:
    """换手率 → Optional[float]（W35 P0-A）：无效值一律 None，禁止 0 冒充缺失。

    治理口径（core/turnover.py is_valid_turnover）：0 < turn < 80 才有效。
    库内历史 turn=0 绝大多数为缺数冒充（2026-09 实测主库 96.9% 行为 0），
    真停牌 0 与假 0 不可分时按无效处理。
    """
    try:
        f = float(v)
    except (TypeError, ValueError):
        return None
    if pd.isna(f) or not (0 < f < 80):
        return None
    return f


def _num(v) -> float:
    try:
        f = float(v)
        return 0.0 if pd.isna(f) else f
    except Exception:
        return 0.0


def resample(daily: pd.DataFrame, freq: str) -> pd.DataFrame:
    """日 K（中文列）→ 周/月 K（口径与旧仓 kline_resampler 一致）。"""
    if daily is None or daily.empty:
        return daily
    df = daily.copy()
    df['日期'] = pd.to_datetime(df['日期'])
    df = df.sort_values('日期').drop_duplicates(subset=['日期'], keep='last')
    # 无交易日历 → 剔除周末（旧仓无日历时的兜底）
    df = df[df['日期'].dt.dayofweek < 5]
    for col in ['开盘价', '最高价', '最低价', '收盘价', '成交量', '成交额', '换手率']:
        if col not in df.columns:
            df[col] = None
    counts = df.set_index('日期').resample(_RULE[freq]).size()
    resampled = df.set_index('日期').resample(_RULE[freq]).agg(_AGG)
    resampled = resampled.dropna(subset=['收盘价'])
    keep = counts >= _MIN_BARS[freq]
    keep = keep.reindex(resampled.index, fill_value=False)
    if len(keep) > 0:
        keep.iloc[-1] = True  # 进行中的最新周期必须保留
    resampled = resampled[keep]
    resampled['涨跌幅'] = resampled['收盘价'].pct_change() * 100
    out = resampled.reset_index()
    out['日期'] = out['日期'].dt.strftime('%Y-%m-%d')
    return out

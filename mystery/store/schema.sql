-- mystery 本地库 schema（与现网 mystery_cache.db 兼容；幂等建表，不做改列迁移）
-- 由 MysteryDB.__init__ 在库不存在或缺表时自动执行

-- 1. 证券信息表（代码/名称/类型/行业）
CREATE TABLE IF NOT EXISTS stock_industry_info (
    code        TEXT PRIMARY KEY,
    code_name   TEXT,
    ipo_date    TEXT,
    out_date    TEXT,
    type        TEXT,
    status      TEXT,
    industry    TEXT
);

-- 2. 核心行情表（联合主键，日/周/月线合并存储）
CREATE TABLE IF NOT EXISTS stock_kline_data (
    code      TEXT NOT NULL,
    date      TEXT NOT NULL,
    period    TEXT NOT NULL,
    open      REAL,
    high      REAL,
    low       REAL,
    close     REAL,
    preclose  REAL,
    volume    REAL,
    amount    REAL,
    adjustflag REAL,
    turn      REAL,
    tradestatus REAL,
    pctChg    REAL,
    isST      REAL,
    PRIMARY KEY (code, date, period)
);
CREATE INDEX IF NOT EXISTS idx_kline_fast_query
    ON stock_kline_data (code, period, date);
-- W117：按日/按票的全市场聚合索引（换手率回算、scan auto_sync 覆盖检查）。
-- date 列均为标准10位 YYYY-MM-DD，可直接比较；无此索引时 COUNT(DISTINCT code)
-- 全表扫描 555万行需 70-150s，加索引后 1.8s。
CREATE INDEX IF NOT EXISTS idx_kline_period_date
    ON stock_kline_data (period, date);
CREATE INDEX IF NOT EXISTS idx_kline_period_code
    ON stock_kline_data (period, code);

-- 3. 基本面快照表
CREATE TABLE IF NOT EXISTS stock_financial_data (
    code         TEXT NOT NULL,
    report_date  TEXT NOT NULL,
    roe REAL, roe_avg REAL, np_margin REAL, gp_margin REAL,
    net_profit REAL, eps_ttm REAL, PB REAL, PE REAL,
    divid_cash REAL,
    dividend_yield REAL, dividend_per_share REAL,  -- W187: TTM股息率% / 每股股息(元)
    PRIMARY KEY (code, report_date)
);
CREATE INDEX IF NOT EXISTS idx_financial_query
    ON stock_financial_data (code, report_date DESC);

-- 4. （已清理）原 mystery_analysis_cache 为孤儿死表：无代码引用，真实分析结果缓存为 analysis_cache（migrations/002_analysis_cache.sql 创建）。
--    清理见 migrations/004_drop_orphan_analysis_cache.sql（DROP TABLE IF EXISTS，幂等）。

-- 5. 行业板块指数行情表（真实指数，非个股抽样）
CREATE TABLE IF NOT EXISTS sector_kline (
    sector_code TEXT NOT NULL,
    sector_name TEXT NOT NULL,
    trade_date  TEXT NOT NULL,
    open REAL NOT NULL, high REAL NOT NULL,
    low REAL NOT NULL, close REAL NOT NULL,
    volume INTEGER NOT NULL, amount REAL NOT NULL,
    source_type TEXT DEFAULT 'ths',
    update_time TIMESTAMP DEFAULT CURRENT_TIMESTAMP,
    PRIMARY KEY (sector_code, trade_date)
);
CREATE INDEX IF NOT EXISTS idx_sector_kline_date
    ON sector_kline (trade_date, sector_code);
CREATE INDEX IF NOT EXISTS idx_sector_kline_code_date
    ON sector_kline (sector_code, trade_date DESC);

-- 6. 板块元数据表
CREATE TABLE IF NOT EXISTS sector_meta (
    sector_code TEXT PRIMARY KEY,
    sector_name TEXT NOT NULL,
    parent_type TEXT,
    base_code TEXT,
    is_active INTEGER DEFAULT 1,
    last_sync_date TEXT
);

-- 7. 股票-板块关系表
CREATE TABLE IF NOT EXISTS stock_sector_rel (
    stock_code  TEXT NOT NULL,
    sector_code TEXT NOT NULL,
    is_primary  INTEGER DEFAULT 0,
    PRIMARY KEY (stock_code, sector_code)
);

-- 8. 板块成分表
CREATE TABLE IF NOT EXISTS sector_constituents (
    sector_code TEXT NOT NULL,
    stock_code  TEXT NOT NULL,
    stock_name  TEXT,
    PRIMARY KEY (sector_code, stock_code)
);

-- 9. 缠论结构缓存：行情日变化或 czsc_ver 变化才失效
CREATE TABLE IF NOT EXISTS chan_cache (
  symbol TEXT, freq TEXT, trade_date TEXT, czsc_ver TEXT,
  payload_json TEXT,
  PRIMARY KEY(symbol, freq, trade_date, czsc_ver)
);

-- 10. 扫描任务（W18 起按 scan_type 分类；W77 改为每类保留最近若干份；
--     W79 增加可解释性列：范围/股票池/limit/耗时/三浪开关）
--     新库直接带全部列；老库由 migrations/006_scan_job_meta.sql 补列（幂等）。
CREATE TABLE IF NOT EXISTS scan_jobs (
  id INTEGER PRIMARY KEY AUTOINCREMENT,
  trade_date TEXT, started_at TEXT, finished_at TEXT, n_ok INTEGER, n_fail INTEGER,
  scan_type TEXT DEFAULT 'market',
  scope TEXT DEFAULT '',              -- watchlist/limit/full/sector/board（W79）
  universe_n INTEGER,                 -- 本次扫描股票池只数（limit 后）
  limit_n INTEGER,                    -- limit 参数（None → NULL）
  duration_sec REAL,                  -- 扫描耗时（秒，含 auto_sync/三浪收尾/写库）
  wave3_enabled INTEGER DEFAULT 0,   -- 是否启用三浪（1/0）
  wave3_mode TEXT DEFAULT ''         -- 三浪上限模式 auto/fixed/full/off
);

-- 11. 扫描结果（三类信号 + 完整 payload）
CREATE TABLE IF NOT EXISTS scan_results (
  job_id INTEGER, symbol TEXT, trade_date TEXT,
  score REAL, true_resonance INTEGER,
  vap_atr_break INTEGER, chip_low INTEGER,
  payload_json TEXT,
  PRIMARY KEY (job_id, symbol)
);

-- 12. 后台扫描任务台账（W77）：启动/进度/终态全留痕，服务重启后仍可查。
--     与 scan_jobs 通过 job_id 关联；详见 mystery/services/bg_task_log.py。
CREATE TABLE IF NOT EXISTS bg_task_log (
  id           TEXT PRIMARY KEY,
  label        TEXT NOT NULL,
  status       TEXT NOT NULL,
  done         INTEGER DEFAULT 0,
  total        INTEGER DEFAULT 0,
  stage        TEXT DEFAULT '',
  created_at   TEXT NOT NULL,
  updated_at   TEXT NOT NULL,
  job_id       INTEGER,
  n_results    INTEGER DEFAULT 0,
  error        TEXT DEFAULT '',
  scan_type    TEXT DEFAULT ''
);
CREATE INDEX IF NOT EXISTS idx_bg_task_log_created
  ON bg_task_log (created_at DESC);

-- W156：个股评论 + 定制观测条件（规则组 + 子条件）
-- 新库由本迁移建表；幂等 CREATE TABLE IF NOT EXISTS。
CREATE TABLE IF NOT EXISTS stock_comment (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    symbol TEXT NOT NULL,
    content TEXT NOT NULL,
    created_at TEXT,
    updated_at TEXT
);
CREATE INDEX IF NOT EXISTS idx_comment_symbol ON stock_comment(symbol);
CREATE TABLE IF NOT EXISTS watch_rule (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    symbol TEXT NOT NULL,
    name TEXT NOT NULL DEFAULT '',
    logic TEXT NOT NULL DEFAULT 'AND',
    reason TEXT NOT NULL DEFAULT '',
    enabled INTEGER NOT NULL DEFAULT 1,
    notify INTEGER NOT NULL DEFAULT 1,
    last_hit_date TEXT DEFAULT '',
    hit_count INTEGER DEFAULT 0,
    created_at TEXT,
    updated_at TEXT
);
CREATE INDEX IF NOT EXISTS idx_watch_rule_symbol ON watch_rule(symbol);
CREATE TABLE IF NOT EXISTS watch_condition (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    rule_id INTEGER NOT NULL,
    metric TEXT NOT NULL,
    period TEXT NOT NULL,
    n INTEGER DEFAULT 0,
    op TEXT NOT NULL,
    threshold REAL,
    note TEXT DEFAULT '',
    sort_no INTEGER DEFAULT 0
);
CREATE INDEX IF NOT EXISTS idx_watch_cond_rule ON watch_condition(rule_id);

-- W176：观测条件多标的（一个规则绑定多个个股/板块/指数）
-- watch_rule.symbol 保留兼容：单标的=原代码，多标的='MULTI'；真正标的在本表。
CREATE TABLE IF NOT EXISTS watch_rule_target (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    rule_id INTEGER NOT NULL,
    symbol TEXT NOT NULL,
    name TEXT NOT NULL DEFAULT '',
    sec_type TEXT NOT NULL DEFAULT 'stock',
    sort_no INTEGER DEFAULT 0,
    UNIQUE(rule_id, symbol)
);
CREATE INDEX IF NOT EXISTS idx_wrt_rule ON watch_rule_target(rule_id);

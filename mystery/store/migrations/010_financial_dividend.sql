-- W187：stock_financial_data 增加股息率/每股股息独立列。
-- 新库由 schema.sql 直接建出全部列；本迁移为已有生产库补列。
-- 每条 ALTER 独立语句，框架容忍 "duplicate column name"（新库重复应用不报错）。
-- dividend_yield：TTM 股息率%（近12个月每股现金分红 ÷ 现价 × 100）。
-- dividend_per_share：近12个月每股现金分红（元，税前）。
-- 旧行值为 NULL，Web/Excel 展示有兜底，历史行不回填。
-- 旧列 divid_cash 保留不动（语义混乱：Excel 当"股息"、Web 当"股息率%"），
-- 新展示统一取 dividend_yield。
ALTER TABLE stock_financial_data ADD COLUMN dividend_yield REAL;
ALTER TABLE stock_financial_data ADD COLUMN dividend_per_share REAL;

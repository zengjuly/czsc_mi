import sqlite3, datetime
db = "/home/ubuntu/stock/data/db/mystery_cache.db"
c = sqlite3.connect(db)
now = datetime.datetime.now().strftime("%Y-%m-%d %H:%M:%S")
rules = [
    ("🐉 选妖四标准（宽松）", "AND",
     "市值<50亿 + 股价<10元 + 筹码洗净 + 底部横盘久未主升（宽松：120日涨幅<30%、距MA250<20%、无连板）",
     [("mcap_lt","daily","lt",50,"小市值门槛：流通市值<50亿"),
      ("price_lt","daily","lt",10,"低价门槛：股价<10元"),
      ("chip_clean","daily","is",None,"不看基本面，仅以换手/波动刻画筹码"),
      ("base_consolidation","daily","loose",None,"底部横盘宽松口径")]),
    ("🐉 选妖四标准（严格）", "AND",
     "同上四门槛，严格横盘口径（60日振幅<20%、距MA250<10%、无连板）",
     [("mcap_lt","daily","lt",50,"小市值门槛：流通市值<50亿"),
      ("price_lt","daily","lt",10,"低价门槛：股价<10元"),
      ("chip_clean","daily","is",None,"不看基本面，仅以换手/波动刻画筹码"),
      ("base_consolidation","daily","strict",None,"底部横盘严格口径")]),
    ("🐉 首板复盘池（只复盘首板）", "AND",
     "收盘后只复盘首板涨停股，2板以上高位一律不进入复盘池",
     [("first_limit_up","daily","is",None,"当天首板涨停"),
      ("limit_streak","daily","lte",1,"排除2-3板以上高位接力")]),
    ("🐉 首板回踩·第三天低吸", "AND",
     "大周期趋势向好 + 首板后两天缩量回踩不破5日线，第三天低吸博弈第四天二板",
     [("yaogu_buy","daily","is",None,"首板后两天缩量回踩达标，第三天低吸窗口"),
      ("major_trend","daily","loose",None,"大周期趋势向好"),
      ("pullback_ma5","daily","loose",None,"缩量回踩不破5日线（宽松）")]),
    ("⛔ 2板以上高位接力回避", "AND",
     "坚决放弃2-3板以上的高位接力",
     [("limit_streak","daily","gte",2,"连板>=2，高位回避"),
      ("yaogu_avoid","daily","is",None,"高位接力回避标记")]),
]
for name, logic, reason, conds in rules:
    old = [r[0] for r in c.execute("SELECT id FROM watch_rule WHERE name=?", (name,)).fetchall()]
    for rid in old:
        c.execute("DELETE FROM watch_condition WHERE rule_id=?", (rid,))
        c.execute("DELETE FROM watch_rule_target WHERE rule_id=?", (rid,))
        c.execute("DELETE FROM watch_rule WHERE id=?", (rid,))
    cur = c.execute(
        "INSERT INTO watch_rule(symbol,name,logic,reason,enabled,notify,created_at,updated_at) "
        "VALUES('ALL_WATCHLIST',?,?,?,1,0,?,?)", (name, logic, reason, now, now))
    rid = cur.lastrowid
    c.execute("INSERT INTO watch_rule_target(rule_id,symbol,name,sec_type,sort_no) VALUES(?,?,?,?,0)",
              (rid, "ALL_WATCHLIST", "全部自选股", "all"))
    for i, (metric, period, op, thr, note) in enumerate(conds):
        c.execute("INSERT INTO watch_condition(rule_id,metric,period,n,op,threshold,note,sort_no) "
                  "VALUES(?,?,?,0,?,?,?,?)", (rid, metric, period, op, thr, note, i))
    print("生成规则", rid, name, "条件数", len(conds))
c.commit()
print("总规则数", c.execute("SELECT COUNT(*) FROM watch_rule").fetchone()[0])

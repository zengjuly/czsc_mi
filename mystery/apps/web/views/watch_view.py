"""mystery.apps.web.views.watch_view - W156 个股评论 + 定制观测条件的 Streamlit 视图。

三个入口：
- render_stock_comments(symbol)  嵌到个股详情页底部
- view_watch_rules_page()        侧边栏独立页：规则增删改查 + 手动检测
- render_watch_summary_table()   后台任务台账里的观测汇总表格
"""
from __future__ import annotations

import json
import pandas as pd
import streamlit as st

from mystery.services import watch_service


def _db():
    from mystery.store.db import MysteryDB
    return MysteryDB()


def _sync_rules(db, reason: str):
    """W161：规则增删改后导出 + 触发 mi_fav 推送（异常隔离，绝不影响保存）。"""
    try:
        from mystery.services import watch_sync
        watch_sync.sync_after_change(db, reason=reason)
    except Exception:  # noqa: BLE001
        pass


# ---------- 股票代码选择（与「添加自选股」输入框一致：名称/代码/拼音首字母联想） ----------
def _stock_pick(label: str, key: str, default_code: str = "") -> tuple:
    """全市场股票 selectbox，选项「名称（代码） · 首字母」。

    复用自选股页同一套选项源（components._stock_pick_options，带 W104 拼音后缀），
    Streamlit selectbox 大小写不敏感子串过滤 → 输入 gzmt 命中贵州茅台、输入
    600519 命中代码。返回 (symbol, name)；default_code 用于编辑时预选。
    """
    from mystery.core.pinyin import parse_option as _parse_option
    from mystery.apps.web.views.components import _stock_pick_options

    options = list(_stock_pick_options())
    default_idx = 0
    if default_code:
        for i, opt in enumerate(options):
            if _parse_option(opt)[0] == default_code:
                default_idx = i
                break
        else:
            # 规则里存的代码不在全市场列表（退市/自定义）→ 追加候选，避免丢失
            options.insert(0, f"未知（{default_code}）")
            default_idx = 0
    pick = st.selectbox(label, options, index=default_idx, key=key)
    code, name = _parse_option(pick)
    return code, name


_METRICS = ["ma", "macd", "bias"]
_PERIODS = ["daily", "weekly", "30m", "60m"]
_MA_OPS = ["above", "below", "golden", "death"]
_MACD_OPS = ["golden", "death", "above_zero", "below_zero"]
_BIAS_OPS = ["gt", "lt"]
_OP_BY_METRIC = {"ma": _MA_OPS, "macd": _MACD_OPS, "bias": _BIAS_OPS}


# ---------- 个股评论 ----------
def render_stock_comments(symbol: str):
    db = _db()
    st.markdown("---")
    st.subheader(f"📝 个股评论（{symbol}）")
    with st.expander("新增评论", expanded=False):
        txt = st.text_area("评论内容", key=f"cmt_new_{symbol}", height=70)
        if st.button("保存评论", key=f"cmt_save_{symbol}"):
            if txt.strip():
                db.add_comment(symbol, txt.strip())
                st.success("已保存")
                st.rerun()
            else:
                st.warning("内容不能为空")
    comments = db.list_comments(symbol)
    if not comments:
        st.caption("暂无评论")
        return
    for c in comments:
        col1, col2, col3 = st.columns([6, 1, 1])
        with col1:
            st.markdown(f"**#{c['id']}** {c['content']}")
            st.caption(f"{c.get('created_at','')}" + (f" · 更新 {c['updated_at']}" if c.get('updated_at') != c.get('created_at') else ""))
        with col2:
            if st.button("编辑", key=f"cmt_edit_{c['id']}"):
                st.session_state[f"cmt_editing_{c['id']}"] = c["content"]
        with col3:
            if st.button("删除", key=f"cmt_del_{c['id']}"):
                db.delete_comment(c["id"])
                st.rerun()
        if st.session_state.get(f"cmt_editing_{c['id']}") is not None:
            new = st.text_input("修改内容", value=st.session_state[f"cmt_editing_{c['id']}"],
                                key=f"cmt_editval_{c['id']}")
            c1, c2 = st.columns(2)
            if c1.button("保存修改", key=f"cmt_upsave_{c['id']}"):
                db.update_comment(c["id"], new.strip())
                st.session_state.pop(f"cmt_editing_{c['id']}", None)
                st.rerun()
            if c2.button("取消", key=f"cmt_ucancel_{c['id']}"):
                st.session_state.pop(f"cmt_editing_{c['id']}", None)
                st.rerun()


# ---------- 观测规则管理页 ----------
def _cond_editor(prefix: str) -> dict:
    c1, c2, c3 = st.columns(3)
    with c1:
        metric = st.selectbox("指标", _METRICS, key=f"{prefix}_metric")
    with c2:
        period = st.selectbox("级别", _PERIODS, key=f"{prefix}_period")
    with c3:
        op = st.selectbox("操作", _OP_BY_METRIC[metric], key=f"{prefix}_op")
    c4, c5 = st.columns(2)
    cond = {"metric": metric, "period": period, "op": op}
    with c4:
        if metric == "ma":
            cond["n"] = st.number_input("均线周期N", min_value=2, value=233, key=f"{prefix}_n")
            if op in ("golden", "death"):
                cond["n2"] = st.number_input("长均线N2", min_value=2, value=20, key=f"{prefix}_n2")
        elif metric == "macd":
            cond["n"] = st.number_input("fast", min_value=2, value=12, key=f"{prefix}_fast")
            cond["n2"] = st.number_input("slow", min_value=2, value=26, key=f"{prefix}_slow")
            cond["signal"] = st.number_input("signal", min_value=2, value=9, key=f"{prefix}_sig")
        else:
            cond["n"] = st.number_input("BIAS周期N", min_value=2, value=20, key=f"{prefix}_biasn")
    with c5:
        if metric == "bias":
            cond["threshold"] = st.number_input("阈值(%)", value=5.0, key=f"{prefix}_thr")
        cond["note"] = st.text_input("条件理由", key=f"{prefix}_note",
                                     placeholder="如：站上年线代表中长期趋势转强")
    return cond


def view_watch_rules_page():
    st.header("🎯 定制观测条件（与/或 + 飞书通知）")
    db = _db()
    st.caption("支持均线(MA)/MACD/乖离率(BIAS) 多级别条件，按 AND/OR 组合；"
               "条件成立时飞书通知并附上条件与观测理由。每日每规则首次成立通知一次。")

    with st.expander("➕ 新增观测规则", expanded=False):
        # W158：与「添加自选股」一致的选择器——支持名称/代码/拼音首字母联想
        symbol, stock_name = _stock_pick("选择股票（输入名称/代码/拼音，如 gzmt）", key="wr_symbol_pick")
        st.caption(f"已选：{stock_name or '—'}（{symbol or '—'}）")
        name = st.text_input("规则名称", key="wr_name")
        logic = st.radio("条件关系", ["AND", "OR"], horizontal=True, key="wr_logic")
        reason = st.text_area("观测理由（随通知发出）", key="wr_reason", height=60)
        enabled = st.checkbox("启用", value=True, key="wr_enabled")
        notify = st.checkbox("成立时飞书通知", value=True, key="wr_notify")
        ncond = st.number_input("条件数量", min_value=1, max_value=8, value=1, key="wr_ncond")
        conds = []
        for i in range(int(ncond)):
            st.markdown(f"**条件 {i+1}**")
            conds.append(_cond_editor(f"wr_c{i}"))
        if st.button("保存规则", type="primary", key="wr_save"):
            if not symbol:
                st.warning("请选择股票")
            else:
                rid = db.add_rule(symbol, name.strip(), logic, reason.strip(),
                                  enabled, notify, conds)
                _sync_rules(db, "watch_rule_added")
                st.success(f"已保存规则 #{rid}（{stock_name or symbol}）")
                st.rerun()

    st.subheader("规则列表")
    rules = db.list_rules()
    if not rules:
        st.info("暂无规则，先在上方新增")
        return
    for r in rules:
        with st.expander(f"#{r['id']} {r['symbol']} {r['name']} [{r['logic']}] "
                         + ("启用" if r.get("enabled") else "停用")):
            st.markdown(f"**观测理由**：{r.get('reason') or '（无）'}")
            st.markdown(f"**关系**：{r['logic']} ｜ 通知：{'开' if r.get('notify') else '关'} "
                        f"｜ 最近命中：{r.get('last_hit_date') or '—'} ｜ 命中 {r.get('hit_count',0)} 次")
            for c in r["conditions"]:
                st.caption(f"- {c['metric']}/{c['period']}/{c['op']} n={c['n'] or '-'} "
                           f"n2={c.get('n2') or '-'} thr={c.get('threshold') or '-'} · {c['note']}")
            c1, c2 = st.columns(2)
            if c1.button("编辑", key=f"wr_edit_{r['id']}"):
                st.session_state[f"wr_editing_{r['id']}"] = True
            if c2.button("删除", key=f"wr_del_{r['id']}"):
                db.delete_rule(r["id"])
                _sync_rules(db, "watch_rule_deleted")
                st.rerun()
            if st.session_state.get(f"wr_editing_{r['id']}"):
                # W158：编辑同样用带拼音联想的选择器，默认预选当前股票
                new_symbol, _new_sn = _stock_pick("修改股票", key=f"wr_es_{r['id']}",
                                                  default_code=r["symbol"])
                new_name = st.text_input("名称", value=r["name"], key=f"wr_en_{r['id']}")
                new_reason = st.text_area("观测理由", value=r["reason"], key=f"wr_er_{r['id']}")
                new_logic = st.radio("关系", ["AND", "OR"],
                                     index=0 if r["logic"] == "AND" else 1,
                                     key=f"wr_el_{r['id']}")
                e1, e2 = st.columns(2)
                if e1.button("保存修改", key=f"wr_us_{r['id']}"):
                    db.update_rule(r["id"], symbol=new_symbol, name=new_name,
                                   reason=new_reason, logic=new_logic)
                    _sync_rules(db, "watch_rule_updated")
                    st.session_state.pop(f"wr_editing_{r['id']}", None)
                    st.rerun()
                if e2.button("取消", key=f"wr_uc_{r['id']}"):
                    st.session_state.pop(f"wr_editing_{r['id']}", None)
                    st.rerun()

    st.markdown("---")
    st.subheader("🧪 手动检测（含飞书通知）")
    if st.button("运行观测检测", type="primary", key="wr_check"):
        with st.spinner("检测中..."):
            res = watch_service.evaluate_all(db, notify=True)
        st.success(f"检测完成：{len(res['rows'])} 条规则，本次通知 {res['notified']} 条")
        st.dataframe(pd.DataFrame(res["rows"]), use_container_width=True, hide_index=True)


def render_watch_summary_table():
    """后台任务台账的观测汇总表格（只读 + 手动刷新检测）。"""
    db = _db()
    rows = watch_service.list_rules_with_status(db)
    st.markdown("#### 🎯 定制观测汇总")
    if not rows:
        st.caption("暂无观测规则（可在左侧「观测条件」页新增）")
        return
    st.dataframe(pd.DataFrame(rows), use_container_width=True, hide_index=True,
                 column_config={"观测理由": st.column_config.TextColumn(width="large")})
    if st.button("立即检测并通知", key="wr_bg_check"):
        with st.spinner("检测中..."):
            res = watch_service.evaluate_all(db, notify=True)
        st.success(f"本次通知 {res['notified']} 条")
        st.dataframe(pd.DataFrame(res["rows"]), use_container_width=True, hide_index=True)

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


# ---------- W176: 多标的编辑器（个股/板块/指数 + 全部自选股） ----------
def _parse_target_text(text: str) -> list:
    """把逗号/空格/换行/分号分隔的代码串解析为 targets 列表。

    代码自带名称（如「贵州茅台(600519.SH)」）时一并解析；否则名称留空。
    """
    import re
    out, seen = [], set()
    for tok in re.split(r'[\s,，;；、]+', (text or '').strip()):
        tok = tok.strip()
        if not tok:
            continue
        m = re.search(r'[(（]([0-9A-Za-z._]{4,20})[)）]\s*$', tok)
        if m:
            code, nm = m.group(1), tok[:m.start()].strip()
        else:
            code, nm = tok, ''
        if code in seen:
            continue
        seen.add(code)
        sec = 'stock'
        cu = code.upper()
        if cu.startswith('THS_') or cu.endswith('.TI'):
            sec = 'sector'
        elif re.match(r'^\d{6}\.(SH|SZ|BJ)$', cu) and cu[:1] in '039':
            # 常见指数段：000xxx.SH(上证)、399xxx.SZ(深证)；个股也可能是000开头，
            # 这里不做强判定，交由用户以代码区分，默认仍按 stock 处理。
            sec = 'stock'
        out.append({'symbol': code, 'name': nm, 'sec_type': sec})
    return out


def _targets_editor(state_key: str, default_targets: list = None) -> list:
    """多标的选择器：输入框 + 股票下拉添加 + 全部自选股；返回 targets 列表。"""
    if state_key not in st.session_state:
        st.session_state[state_key] = list(default_targets or [])
    tgts = st.session_state[state_key]
    # 单只股票（拼音联想）
    from mystery.core.pinyin import parse_option as _parse_option
    code, nm = _stock_pick("添加单只股票（名称/代码/拼音）", key=f"{state_key}_pick")
    a1, a2 = st.columns([3, 1])
    if a2.button("＋ 添加", key=f"{state_key}_add"):
        if code and all(t.get('symbol') != code for t in tgts):
            tgts.append({'symbol': code, 'name': nm, 'sec_type': 'stock'})
            st.session_state[state_key] = tgts
    # 全部自选股
    if st.checkbox("选择全部自选股", key=f"{state_key}_allwl"):
        try:
            from mystery.services import watchlist as _wl
            for it in _wl.load_watchlist_items():
                s = it.get('symbol', '')
                if s and all(t.get('symbol') != s for t in tgts):
                    tgts.append({'symbol': s, 'name': it.get('name', ''), 'sec_type': 'stock'})
            st.session_state[state_key] = tgts
        except Exception:
            pass
    # 手工输入多个代码
    txt = st.text_area("或输入多个代码（个股/板块/指数，逗号或换行分隔，如 600150.SH, ths_885418, 000001.SH）",
                       key=f"{state_key}_text", height=70)
    b1, b2 = st.columns([1, 1])
    if b1.button("解析并加入", key=f"{state_key}_parse"):
        for t in _parse_target_text(txt):
            if all(x.get('symbol') != t['symbol'] for x in tgts):
                tgts.append(t)
        st.session_state[state_key] = tgts
    if b2.button("清空标的", key=f"{state_key}_clear"):
        st.session_state[state_key] = []
        st.rerun()
    if tgts:
        st.caption(f"已选 {len(tgts)} 个标的：" +
                   "、".join(f"{t.get('name') or ''}({t['symbol']})" for t in tgts[:20]) +
                   ("…" if len(tgts) > 20 else ""))
    else:
        st.caption("⚠️ 尚未选择标的（必需）")
    return list(st.session_state[state_key])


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
        # W176: 多标的（个股/板块/指数 + 全部自选股）
        tgts_new = _targets_editor("wr_targets_new")
        symbol = tgts_new[0]['symbol'] if tgts_new else ''
        stock_name = tgts_new[0].get('name', '') if tgts_new else ''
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
            if not tgts_new:
                st.warning("请选择至少一个标的")
            else:
                rid = db.add_rule(symbol, name.strip(), logic, reason.strip(),
                                  enabled, notify, conds, targets=tgts_new)
                _sync_rules(db, "watch_rule_added")
                st.session_state.pop("wr_targets_new", None)
                st.success(f"已保存规则 #{rid}（{len(tgts_new)} 个标的）")
                st.rerun()

    st.subheader("规则列表")
    rules = db.list_rules()
    if not rules:
        st.info("暂无规则，先在上方新增")
        return
    for r in rules:
        _tgt_disp = "、".join(
            (t.get('name') or '') + f"({t['symbol']})" for t in (r.get('targets') or []))
        with st.expander(f"#{r['id']} {r['name']} [{r['logic']}] "
                         + f"标的{len(r.get('targets') or [])}个 "
                         + ("启用" if r.get("enabled") else "停用")):
            st.markdown(f"**标的**：{_tgt_disp or r['symbol']}")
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
                # W176: 编辑用多标的编辑器，默认载入当前标的
                new_tgts = _targets_editor(f"wr_targets_{r['id']}", r.get('targets'))
                new_symbol = new_tgts[0]['symbol'] if new_tgts else ''
                new_name = st.text_input("名称", value=r["name"], key=f"wr_en_{r['id']}")
                new_reason = st.text_area("观测理由", value=r["reason"], key=f"wr_er_{r['id']}")
                new_logic = st.radio("关系", ["AND", "OR"],
                                     index=0 if r["logic"] == "AND" else 1,
                                     key=f"wr_el_{r['id']}")
                e1, e2 = st.columns(2)
                if e1.button("保存修改", key=f"wr_us_{r['id']}"):
                    if not new_tgts:
                        st.warning("请保留至少一个标的")
                    else:
                        db.update_rule(r["id"], symbol=new_symbol, name=new_name,
                                       reason=new_reason, logic=new_logic,
                                       targets=new_tgts)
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

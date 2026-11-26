"""mystery.apps.web.views.yearline_view — 250 日线主升浪战法参数配置页（W178）。

所有战法阈值 / 筛选参数在此页调节，保存到 runtime_settings 覆盖层，
Web 扫描 / CLI / 回测同口径、热生效（下次扫描即按新参数），可一键还原。
表单元数据直接复用 core.yearline_wave.PARAM_FIELDS（单一来源，不重复定义）。
"""
from __future__ import annotations

import streamlit as st

from mystery.core import yearline_wave as yw
from mystery.services import runtime_settings as rts


def _cast(kind: str, value, default):
    try:
        if kind == "int":
            return int(float(value))
        if kind == "float":
            return float(value)
        return str(value)
    except (TypeError, ValueError):
        return default


def view_yearline_page():
    st.header("📈 250 日线主升浪战法 · 参数配置")
    st.caption(
        "六字诀：**平·粘·翘·穿·踩·涨**。所有阈值在此调节，保存后写入配置覆盖层，"
        "下次全市场扫描 / 自选股扫描 / 回测即按新参数生效（无需重启）。"
        "改过的参数以「已自定义」标记，可一键还原到代码默认。")

    disp = rts.yearline_options_display()
    eff = rts.yearline_options_effective()
    customized = rts.yearline_override_exists()

    # 总开关
    on = str(disp.get("MYSTERY_YEARLINE_ENABLED", "1")).strip() not in ("0", "false", "no", "off")
    c1, c2 = st.columns([3, 1])
    with c1:
        enabled = st.toggle("启用 250 战法扫描（关闭则不写入该字段）", value=on,
                            key="yl_enabled")
    with c2:
        st.markdown("&nbsp;")
        if customized:
            if st.button("♻ 一键还原默认", key="yl_reset", use_container_width=True):
                rts.clear_yearline_override()
                st.success("已还原默认参数，下次扫描生效")
                st.rerun()
        else:
            st.caption("当前：代码默认")

    st.divider()
    st.subheader("参数（按六字诀分组）")
    st.caption("标注 `●` 的键为已自定义（覆盖层里有值）。数值框留空表示不改（保持默认/继承）。")

    with st.form("yearline_params_form"):
        collected = {}
        for group, fields in yw.PARAM_FIELDS:
            with st.expander(f"**{group}**", expanded=(group in ("穿·均线上穿", "止损·有效跌破"))):
                for key, label, kind, lo, hi, step, help_txt in fields:
                    env_key = "MYSTERY_YL_" + key
                    cur = disp.get(env_key, str(yw.DEFAULTS.get(key, "")))
                    mark = " ●" if env_key in eff else ""
                    col1, col2 = st.columns([2, 3])
                    with col1:
                        st.markdown(f"**{label}**`{key}`{mark}")
                        st.caption(help_txt)
                    with col2:
                        if kind == "select":
                            idx = 0 if str(cur) in ("1", "true", "True") else 1
                            v = st.selectbox("值", options=("启用", "关闭"), index=idx,
                                             key=f"yl_{key}", label_visibility="collapsed")
                            collected[env_key] = "1" if v == "启用" else "0"
                        elif kind == "str":
                            v = st.text_input("值", value=str(cur), key=f"yl_{key}",
                                              label_visibility="collapsed")
                            collected[env_key] = v
                        elif kind == "int":
                            default_int = _cast("int", cur, int(lo or 0))
                            v = st.number_input("值", value=default_int,
                                                min_value=int(lo), max_value=int(hi),
                                                step=int(step or 1), key=f"yl_{key}",
                                                label_visibility="collapsed")
                            collected[env_key] = str(int(v))
                        else:  # float
                            default_flt = _cast("float", cur, float(lo or 0))
                            v = st.number_input("值", value=default_flt,
                                                min_value=float(lo), max_value=float(hi),
                                                step=float(step or 0.01), format="%.4f",
                                                key=f"yl_{key}", label_visibility="collapsed")
                            collected[env_key] = str(float(v))
        collected["MYSTERY_YEARLINE_ENABLED"] = "1" if enabled else "0"
        save = st.form_submit_button("💾 保存参数", type="primary")
        cancel = st.form_submit_button("取消修改")
    if save:
        rts.save_yearline_override(collected)
        st.success("✅ 参数已保存，下次扫描生效。")
        st.rerun()
    if cancel:
        st.rerun()

    st.divider()
    st.subheader("当前生效值（完整）")
    full = rts.yearline_options_display()
    show = {k.replace("MYSTERY_YL_", ""): v
            for k, v in sorted(full.items()) if k != "MYSTERY_YEARLINE_ENABLED"}
    st.dataframe(
        [{"参数": k, "生效值": v,
          "来源": "已自定义" if (("MYSTERY_YL_" + k) in eff) else "默认"}
         for k, v in show.items()],
        use_container_width=True, hide_index=True,
    )

    with st.expander("ℹ 战法说明与回测口径（先看这里）", expanded=False):
        st.markdown(
            "**四前置条件**：年线走平 / 下方均线为支撑 / 短均线多头粘合 / "
            "MA5 上穿 MA250（股价上穿不算）。\n\n"
            "**五阶段**：底部震荡 → 年线走平 → 均线粘合翘头 → 突破回踩确认 → 主升浪多头排列。\n\n"
            "**有效跌破止损**（已按你的口径实现）：收盘相对年线破线幅度 ≥ `STOP_BREAK`（默认3%）"
            " 或 连续 `STOP_CONSEC_DAYS`（默认3）个交易日收盘低于年线，即退出。\n\n"
            "**回测提示**：全历史含牛熊，技术信号本身 α 有限——回测显示牛市组明显优于熊市组。"
            "参数过严会漏票、过松会放大假突破，请结合市场环境使用。\n\n"
            + yw.DISCLAIMER
        )

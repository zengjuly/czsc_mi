"""mystery.apps.web.views.dataops — W190「数据维护」页。

提供两类运维入口（均走独立 CLI 进程 + bg_task_log 台账，可跨进程看进度）：

1. 全量重建：指数/个股/板块/日K/30分K/周K/月K/财务，逐项按钮；
2. 后台任务终止：列出台账 running 任务，一键 stop（systemd unit + pkill）。

所有危险操作（全量重灌、盘中财务）都带确认与说明，避免误触。
"""
from __future__ import annotations

import uuid

import streamlit as st

from .components import _service


def _launch_rebuild(target: str, *, days=None, skip_dividend=False) -> str | None:
    """拉起一个独立 rebuild CLI 进程，写台账，返回 task_id。"""
    from mystery.services import bg_task_log as _btl
    from mystery.services import scan_launcher
    from mystery.services.data_rebuild import REBUILD_TARGETS

    label = f"重建·{REBUILD_TARGETS[target]['label']}"
    tid = uuid.uuid4().hex[:8]
    db_path = _service().market.db.db_path
    _btl.log_start(db_path, tid, label, scan_type="rebuild:" + target)

    argv = [scan_launcher.cli_executable(), "rebuild",
            "--target", target, "--bg-task-id", tid]
    if days:
        argv += ["--days", str(days)]
    if target == "financial" and skip_dividend:
        argv.append("--skip-dividend")
    try:
        info = scan_launcher.launch_command(argv, tid)
        st.success(f"已启动：{label}（task `{tid}`，{info.get('mode')}）")
        return tid
    except Exception as e:  # noqa: BLE001
        _btl.log_finish(db_path, tid, "error", error=str(e)[:300])
        st.error(f"启动失败：{str(e)[:200]}")
        return None


def _render_rebuild_section():
    from mystery.services.data_rebuild import REBUILD_TARGETS
    st.subheader("🔁 全量重建")
    st.caption(
        "每项以独立进程执行并写入任务台账，页面刷新/重启不影响；"
        "耗时项（日K/板块/财务等）建议收盘后运行，进度见下方「后台任务台账」。")
    # 分组：快速项 / 耗时项
    quick = [t for t, m in REBUILD_TARGETS.items() if not m["slow"]]
    slow = [t for t, m in REBUILD_TARGETS.items() if m["slow"]]

    st.markdown("**快速项**")
    cols = st.columns(len(quick) if quick else 1)
    for col, target in zip(cols, quick):
        m = REBUILD_TARGETS[target]
        with col:
            st.caption(m["label"])
            if st.button("重建", key=f"rebuild_{target}", help=m["desc"],
                         use_container_width=True):
                _launch_rebuild(target)

    st.markdown("**耗时项（谨慎，建议收盘后）**")
    c1, c2 = st.columns([2, 3])
    with c1:
        target = st.selectbox(
            "选择重建目标", slow,
            format_func=lambda t: f"{REBUILD_TARGETS[t]['label']}",
            key="rebuild_slow_target")
        m = REBUILD_TARGETS[target]
        st.caption(m["desc"])
        days = None
        skip_div = False
        if target in ("daily", "weekly", "monthly"):
            days = st.number_input("重灌天数", min_value=30, max_value=2000,
                                   value=365, step=30, key="rebuild_days")
        if target == "financial":
            skip_div = st.checkbox("跳过逐票股息（只刷 PE/PB，快）",
                                   value=True, key="rebuild_skip_div")
        if st.button(f"⚠️ 开始重建 · {m['label']}", key="rebuild_slow_go",
                     type="primary"):
            _launch_rebuild(target, days=days, skip_dividend=skip_div)
    with c2:
        st.info(
            "• **指数**：8 只宽基指数日K强制重拉（秒级）。\n"
            "• **个股**：刷新证券主数据 `tickers-cache.json`。\n"
            "• **板块**：板块成分股 + 板块指数日K（分钟级）。\n"
            "• **日/周/月K**：全市场各周期强制重灌（小时级，夜间跑）。\n"
            "• **30分钟K**：自选股 30m 全量重建 + 60m 聚合。\n"
            "• **财务**：全市场 PE/PB/股息率批量重算写库。")


def _render_stop_section():
    from mystery.services import task_control as _tc
    st.subheader("⏹ 后台任务管理")
    running = _tc.running_tasks()
    if not running:
        st.caption("当前无运行中的后台任务。")
        return
    for r in running:
        c1, c2 = st.columns([4, 1])
        with c1:
            done, total = r.get("done") or 0, r.get("total") or 0
            pct = f"{done}/{total}" if total else "启动中"
            st.markdown(
                f"**{r.get('label') or r.get('id')}**（`{r['id']}`）"
                f" · {pct} · {r.get('stage') or '-'}")
            st.caption(f"启动 {r.get('created_at') or '-'} · 更新 "
                       f"{r.get('updated_at') or '-'}")
        with c2:
            if st.button("🛑 终止", key=f"stop_{r['id']}",
                         help="终止该任务的进程并标记台账为已中断"):
                out = _tc.stop_task(r["id"])
                if out.get("ok"):
                    st.warning(f"已终止 `{r['id']}`：{out.get('note')}")
                    st.rerun()
                else:
                    st.error(out.get("note") or "终止失败")


def view_dataops():
    st.header("🛠️ 数据维护（全量重建 / 任务终止）")
    _render_rebuild_section()
    st.divider()
    _render_stop_section()
    st.divider()
    # 复用统一台账（后台任务 + 扫描 job 合并）
    from .components import _render_bg_tasks
    _render_bg_tasks()

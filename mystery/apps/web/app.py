"""mystery.apps.web.app — Streamlit 前端（P3：只调 Service，session 只存结果 dict）。

三视图：个股分析（支持代码/名称搜索 + 自选股）/ 全市场扫描 / 板块钻取。
渲染与计算分离：结果存 session_state，按钮后 fall-through 到展示区（不用 st.stop）。
运行：streamlit run mystery/apps/web/app.py
"""
from __future__ import annotations

import logging
import os
import sys
import threading
import time
import uuid
from datetime import datetime
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parents[3]))

import streamlit as st  # noqa: E402

st.set_page_config(page_title="Mistery 趋势交易分析", layout="wide")

logger = logging.getLogger(__name__)

from mystery.apps.web.nav_cache import (nav_cache_get as _nav_cache_get,
                                        nav_cache_put as _nav_cache_put,
                                        nav_cache_clear as _nav_cache_clear)  # noqa: E402

from mystery.adapters.codes import normalize_symbol  # noqa: E402
from mystery.apps.reports.excel_report import excel_bytes  # noqa: E402
from mystery.config import load_config, output_dir  # noqa: E402
from mystery.core.scan_signals import classify  # noqa: E402
from mystery.core.bc_resonance import bc_resonance as _bc_resonance  # noqa: E402
from mystery.services.analyze import (AnalysisService, chan_enabled,  # noqa: E402
                                      chan_score_enabled)
from mystery.services.scan import (scan_market, latest_scan_job,  # noqa: E402
                                   scan_results_of)
from mystery.services import watchlist as _wl  # noqa: E402
# W64：必须走绝对导入。app.py 由 `streamlit run ...app.py` 以脚本方式加载
# （__package__ 为空），相对导入会抛 "attempted relative import with no known
# parent package"。顶部已把项目根插入 sys.path，故 mystery.apps.web.views.* 可解析。
from mystery.apps.web.views.stock import *  # noqa: E402,F403
from mystery.apps.web.views.scan import *  # noqa: E402,F403
from mystery.apps.web.views.sector import *  # noqa: E402,F403
from mystery.apps.web.views.system import *  # noqa: E402,F403
from mystery.apps.web.views.cron import *  # noqa: E402,F403  # W108：定时任务配置
from mystery.apps.web.views.dataops import *  # noqa: E402,F403  # W190：数据维护页
from mystery.apps.web.views.components import *  # noqa: E402,F403


# ---- W120：czsc 后台预热 -------------------------------------------------
# 首次打开个股缠论图时，_build_czsc 里 `from czsc import CZSC, Freq,
# format_standard_kline` 是一次冷 import，实测约 7.6s，全部由第一个点图的
# 用户承担（官方 lightweight 图同样受影响）。这里在进程加载 app.py 时起一个
# daemon 线程提前 import，等用户点开图时 czsc 已在内存，首次出图从 ~8s 降到
# ~0.2s。线程与主线程并发 import 同一模块由 Python import 锁保证只执行一次，
# 安全；失败静默、不影响 Web。CI/integration 冒烟可设 MYSTERY_SKIP_CZSC_WARMUP=1
# 关闭（测试环境通常未装 czsc，且无需预热）。
def _warmup_czsc():
    try:
        t0 = time.perf_counter()
        import czsc  # noqa: F401
        from czsc import CZSC, Freq, format_standard_kline  # noqa: F401
        logger.info("czsc 预热完成，耗时 %.2fs（首次缠论图不再冷启动）",
                    time.perf_counter() - t0)
    except Exception as e:  # noqa: BLE001
        logger.warning("czsc 预热失败（不影响其它功能）: %s", str(e)[:120])


if os.environ.get("MYSTERY_SKIP_CZSC_WARMUP", "0") != "1":
    threading.Thread(target=_warmup_czsc, name="czsc-warmup",
                     daemon=True).start()

from mystery.apps.web.views.watch_view import view_watch_rules_page
from mystery.apps.web.views.yearline_view import view_yearline_page  # W178

def main():
    # W42 v0.10.15: 访问鉴权门（~/.config/czsc_mi/web_auth.json 存在即启用；
    # 未配置 = 关闭，CI/integration 冒烟零影响）。失败即停，不渲染业务内容。
    from mystery.apps.web.auth import require_login
    if not require_login():
        st.stop()

    # W119：扫描任务详情新标签页直达（?scan_job=ID&sig=...&at=token）。
    # 详情不在全市场扫描页内联加载——带 at token 的新标签页 require_login 已放行，
    # 这里检测 scan_job 参数即派发到独立详情页（query 由详情页读取后清除）。
    try:
        if st.query_params.get("scan_job"):
            view_scan_job_detail()
            return
    except Exception:
        pass  # 非标准 runtime 无 query_params → 走正常导航

    page = st.sidebar.radio("导航", ["个股分析", "自选股", "全市场扫描", "板块钻取",
                                    "真三振池", "系统状态", "板块强度表", "定时任务", "观测条件",
                                    "250战法参数", "数据维护"],
                            key="nav_page",
                            on_change=_clear_subview)
    
    # 检查是否有跳转请求（从扫描结果点击股票）
    jump_target = st.session_state.pop('_jump_to_page', None)
    if jump_target:
        page = jump_target
        # 同步更新 sidebar radio 的显示
        st.session_state['nav_page'] = jump_target
    
    st.sidebar.caption("唯一计算入口：mystery.services.analyze.analyze_one_stock")
    st.sidebar.caption(
        f"chan 开关: {'开' if chan_enabled() else '关'} | "
        f"混合分: {'开' if chan_score_enabled() else '关（默认）'}")
    # 个股页「管理自选」进入的子视图优先
    if st.session_state.get('subview') == 'watchlist':
        view_watchlist_subpage()
        return
    if page == "个股分析":
        view_stock()
    elif page == "自选股":
        view_watchlist_subpage()
    elif page == "全市场扫描":
        view_scan()
    elif page == "真三振池":
        view_true_resonance()
    elif page == "系统状态":
        view_system()
    elif page == "定时任务":
        view_cron_page()
    elif page == "观测条件":
        view_watch_rules_page()
    elif page == "250战法参数":
        view_yearline_page()
    elif page == "数据维护":
        view_dataops()
    elif page == "板块强度表":
        view_sector_strength()
    else:
        # 板块钻取：支持从强度表跳转（预置所选板块）
        jump = st.session_state.pop('jump_sector', None)
        if jump:
            st.session_state['sector_pick'] = f"{jump}"
        view_sector()

main()

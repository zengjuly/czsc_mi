"""W151 回归：所有运维脚本必须双位置探测 .stockrc，兼容两种部署布局。

根因：ALT 的 .stockrc 在 $STOCK_DIR（/opt/stock/.stockrc），而 zz/O1/O2 在
$BASE_DIR（如 /home/ai/ai_runner/.stockrc）。daily_pipeline.sh 等 4 个脚本
曾直接 source $BASE_DIR/.stockrc，在 ALT 上报 "No such file or directory"
导致日报 pipeline rc=1。本测试守卫探测逻辑，防止再次退回单布局假设。
"""
import os
import subprocess
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
SCRIPTS = ROOT / "scripts"

TARGETS = [
    "minute_macd_watch.sh", "daily_feishu.sh", "daily_pipeline.sh",
    "daily_report.sh", "weekly_shares.sh", "start_web.sh",
]

PROBE_LINE = 'if [ ! -f "$BASE_DIR/.stockrc" ] && [ -f "$STOCK_DIR/.stockrc" ]; then CFG_DIR="$STOCK_DIR/.stockrc"; fi'


def test_all_scripts_probe_stockrc_both_layouts():
    """6 个脚本都必须含双位置探测行 + CFG_DIR 兜底引用。"""
    for name in TARGETS:
        src = (SCRIPTS / name).read_text(encoding="utf-8")
        assert PROBE_LINE in src, f"{name}: 缺少 .stockrc 双位置探测行"
        assert "${CFG_DIR:-$BASE_DIR/.stockrc}" in src, f"{name}: source 未走 CFG_DIR 兜底"


def test_no_bare_base_dir_stockrc_source():
    """不得再出现不带 CFG_DIR 兜底的裸 source $BASE_DIR/.stockrc。"""
    bare = 'source "${CZSC_MI_STOCKRC:-$BASE_DIR/.stockrc}"'
    for name in TARGETS:
        src = (SCRIPTS / name).read_text(encoding="utf-8")
        assert bare not in src, f"{name}: 仍是裸 source $BASE_DIR/.stockrc"


def _run_probe(base_dir, stock_dir, explicit=None):
    """抽取真实脚本里的探测+source 行，在模拟布局下执行，返回选中路径。"""
    lines = [
        'if [ ! -f "$BASE_DIR/.stockrc" ] && [ -f "$STOCK_DIR/.stockrc" ]; then CFG_DIR="$STOCK_DIR/.stockrc"; fi',
        'echo "${CZSC_MI_STOCKRC:-${CFG_DIR:-$BASE_DIR/.stockrc}}"',
    ]
    env = dict(os.environ)
    env.update(BASE_DIR=str(base_dir), STOCK_DIR=str(stock_dir))
    env.pop("CZSC_MI_STOCKRC", None)
    if explicit is not None:
        env["CZSC_MI_STOCKRC"] = explicit
    r = subprocess.run(["bash", "-c", "\n".join(lines)], env=env,
                       capture_output=True, text=True, timeout=15)
    assert r.returncode == 0, r.stderr
    return r.stdout.strip()


def test_probe_selects_stockrc_in_base_dir(tmp_path):
    """布局 A（zz/O1/O2）：.stockrc 在 BASE_DIR → 选中 BASE_DIR。"""
    base = tmp_path / "home" / "user"
    stock = base / "stock"
    stock.mkdir(parents=True)
    rc = base / ".stockrc"
    rc.write_text("export X=A\n", encoding="utf-8")
    assert _run_probe(base, stock) == str(rc)


def test_probe_selects_stockrc_in_stock_dir(tmp_path):
    """布局 B（ALT）：.stockrc 在 STOCK_DIR → 选中 STOCK_DIR（原 bug 场景）。"""
    base = tmp_path / "opt"
    stock = base / "stock"
    stock.mkdir(parents=True)
    rc = stock / ".stockrc"
    rc.write_text("export X=B\n", encoding="utf-8")
    assert _run_probe(base, stock) == str(rc)


def test_explicit_env_overrides(tmp_path):
    """显式 CZSC_MI_STOCKRC 优先级最高。"""
    base = tmp_path / "opt"
    stock = base / "stock"
    stock.mkdir(parents=True)
    assert _run_probe(base, stock, explicit="/custom/rc") == "/custom/rc"

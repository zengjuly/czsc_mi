"""W76：运行时配置覆盖层（网页 / CLI 可改、一键还原、热生效）。

职责边界
--------
- 只读写 ``<repo>/data/*.json`` 配置覆盖层文件；**不写业务库**
  （scan_jobs / scan_results / analysis_cache / 自选股一律不碰）。
- core 层零 IO 不变：本模块属 service 层，core 只接受注入后的稀疏 dict。
- 优先级：**显式 env（运维应急）> 覆盖层文件（网页保存）> 代码默认**。
- 覆盖层为「稀疏 dict」：只存用户显式改过的键。没存的键保持代码默认，
  因此「一键还原 = 删除文件」即可，且不会把默认值固化进文件。

W74 缺陷修复
------------
W74 原实现 ``Path(os.environ.get(...) or "") or 默认路径``：``Path("")`` 恒为
``Path(".")`` 且布尔为真，导致生产覆盖层路径退化成当前目录 ``.``，
``exists()`` 恒 True、读取报 ``IsADirectoryError``、保存/还原失效。
本模块统一用 ``resolve_override_path()``：显式 env 非空才用，否则落到
**包位置推导的绝对目录** ``<repo>/data``（与 watchlist.json 同目录），
不受 cwd / ``MYSTERY_DB_PATH`` 影响，保证 Web / CLI / 日报读到同一份文件。
"""
from __future__ import annotations

import json
import logging
import os
from pathlib import Path
from typing import Any, Dict, Iterable, Optional

logger = logging.getLogger(__name__)

# 统一目录：<repo>/data（mystery/services/xxx.py → parents[2] = 仓库根）。
# 可由 MYSTERY_RUNTIME_OVERRIDE_DIR 整体重定向（测试/多实例部署用）。
_dir_raw = (os.environ.get("MYSTERY_RUNTIME_OVERRIDE_DIR") or "").strip()
RUNTIME_OVERRIDE_DIR: Path = (Path(_dir_raw) if _dir_raw
                              else Path(__file__).resolve().parents[2] / "data")


def resolve_override_path(env_key: str, filename: str) -> Path:
    """覆盖层路径：显式 env（非空）优先，否则落到统一目录。

    注意不能用 ``Path(x or "") or default`` —— Path("") 是 Path(".") 且恒真。
    """
    raw = (os.environ.get(env_key) or "").strip()
    return Path(raw) if raw else (RUNTIME_OVERRIDE_DIR / filename)


def load_override(path: Path, allowed_keys: Iterable[str]) -> Dict[str, Any]:
    """读取覆盖层；不存在 / 是目录 / 损坏 → 空 dict，绝不抛错。"""
    allowed = set(allowed_keys)
    try:
        if not path.exists() or path.is_dir():
            return {}
        data = json.loads(path.read_text(encoding="utf-8"))
        return {k: v for k, v in (data or {}).items() if k in allowed}
    except Exception as exc:  # noqa: BLE001
        logger.warning("读取运行时覆盖层失败(%s)，回退空: %s", path, exc)
        return {}


def save_override(path: Path, clean: Dict[str, Any]) -> None:
    """原子写（先 .tmp 再 replace），避免并发/崩溃留下半截 JSON。"""
    path.parent.mkdir(parents=True, exist_ok=True)
    tmp = path.with_name(path.name + ".tmp")
    tmp.write_text(json.dumps(clean, ensure_ascii=False, indent=2,
                              sort_keys=True), encoding="utf-8")
    tmp.replace(path)


def clear_override(path: Path) -> None:
    """一键还原：删除覆盖层文件即可。"""
    try:
        path.unlink(missing_ok=True)
    except OSError as exc:  # noqa: BLE001
        logger.warning("删除运行时覆盖层失败(%s): %s", path, exc)


# ---------------------------------------------------------------------------
# W76：三浪扫描参数（评估上限可在网页改 + 一键还原）
# ---------------------------------------------------------------------------
# 键名沿用 W69/W75 既有 env 名，网页覆盖层与 env 完全等价、可互相覆盖。
SCAN_WAVE3_ENV_KEYS: tuple = (
    "MYSTERY_SCAN_WAVE3",                  # 三浪策略开关 1/0
    "MYSTERY_SCAN_WAVE3_MAX",              # 显式上限：0=强制全量，>0=固定前 N 只
    "MYSTERY_SCAN_WAVE3_AUTO_TRIGGER",     # 自动限流触发阈值：池 > N 只才限
    "MYSTERY_SCAN_WAVE3_AUTO_MAX",         # 自动限流评估上限：仅评前 N 只
    "MYSTERY_SCAN_WAVE3_STRICT",           # 九铁律严格模式 1/0
)

# 生产默认（W75 行为不变）。MAX 默认「未设置」→ 走自动限流，绝不能固化成 0。
SCAN_WAVE3_DEFAULTS: Dict[str, Optional[str]] = {
    "MYSTERY_SCAN_WAVE3": "1",
    "MYSTERY_SCAN_WAVE3_MAX": None,
    "MYSTERY_SCAN_WAVE3_AUTO_TRIGGER": "500",
    "MYSTERY_SCAN_WAVE3_AUTO_MAX": "200",
    "MYSTERY_SCAN_WAVE3_STRICT": "0",
}

# 表单元数据（Web 面板与 CLI 复用，字段口径单一来源）。
SCAN_WAVE3_FIELDS: tuple = (
    ("MYSTERY_SCAN_WAVE3", "三浪策略开关", "select", ("1", "0")),
    ("MYSTERY_SCAN_WAVE3_AUTO_TRIGGER", "自动限流触发阈值(池>N只)",
     "number", (0, 100000, 100)),
    ("MYSTERY_SCAN_WAVE3_AUTO_MAX", "三浪评估上限(前N只)",
     "number", (0, 10000, 50)),
    ("MYSTERY_SCAN_WAVE3_STRICT", "三浪铁律严格模式", "select", ("0", "1")),
)

SCAN_WAVE3_OVERRIDE_PATH: Path = resolve_override_path(
    "MYSTERY_SCAN_WAVE3_OVERRIDE", "scan_wave3_override.json")


def load_scan_wave3_override() -> Dict[str, str]:
    """网页保存的稀疏覆盖层（只含显式设置项）。"""
    return load_override(SCAN_WAVE3_OVERRIDE_PATH, SCAN_WAVE3_ENV_KEYS)


def save_scan_wave3_override(opts: Dict[str, Any]) -> None:
    """保存网页表单：只存已知键、跳过 None/空串（保持稀疏语义）。

    ``MYSTERY_SCAN_WAVE3_MAX="0"`` 是合法显式值（强制全量），必须保留。
    """
    clean: Dict[str, str] = {}
    for k, v in (opts or {}).items():
        if k not in SCAN_WAVE3_ENV_KEYS or v is None:
            continue
        s = str(v).strip()
        if s != "":
            clean[k] = s
    save_override(SCAN_WAVE3_OVERRIDE_PATH, clean)


def clear_scan_wave3_override() -> None:
    """一键还原默认值：删除覆盖层，回到 W75 自动限流 (500/200)。"""
    clear_override(SCAN_WAVE3_OVERRIDE_PATH)


def scan_wave3_override_exists() -> bool:
    """是否已自定义（供面板提示「已修改，可还原」）。"""
    return SCAN_WAVE3_OVERRIDE_PATH.is_file()


def scan_wave3_options_effective() -> Dict[str, str]:
    """实际生效的**稀疏**口径 = 覆盖层文件 + 显式 env（优先级递增）。

    - 不含代码默认值：未设置的键不出现，保持 W75「MAX 未显式设置 →
      自动限流生效」的稀疏语义；
    - Web / CLI / 日报 / 扫描收尾全部经此函数读取，口径绝对一致、热生效；
    - 返回字符串值，解析/兜底仍由 ``wave3_scan._env_int`` 负责。
    """
    out: Dict[str, str] = dict(load_scan_wave3_override())
    for k in SCAN_WAVE3_ENV_KEYS:
        v = os.environ.get(k)
        if v is not None and str(v).strip() != "":
            out[k] = str(v).strip()
    return out


def scan_wave3_options_display() -> Dict[str, str]:
    """面板展示用**完整**生效值 = 生产默认 + 覆盖层 + env。"""
    out: Dict[str, str] = {k: v for k, v in SCAN_WAVE3_DEFAULTS.items()
                           if v is not None}
    out.update(scan_wave3_options_effective())
    return out


def scan_wave3_mode(effective: Optional[Dict[str, str]] = None) -> str:
    """当前评估上限模式：自动限流 / 固定上限 / 强制全量。"""
    eff = effective if effective is not None else scan_wave3_options_effective()
    raw = eff.get("MYSTERY_SCAN_WAVE3_MAX")
    if raw is None or str(raw).strip() == "":
        return "auto"
    try:
        return "full" if int(raw) == 0 else "fixed"
    except (TypeError, ValueError):
        return "fixed"


# ---------------------------------------------------------------------------
# W82：典型 K 线组合形态（网页可勾选/调窗口/日周开关 + 一键还原）
# ---------------------------------------------------------------------------
# 键名即 env 名，网页覆盖层与 env 完全等价、显式 env 优先。
CANDLE_ENV_KEYS: tuple = (
    "MYSTERY_CANDLE_ENABLED",       # 形态分析总开关 1/0
    "MYSTERY_CANDLE_DAILY",         # 日 K 单独分析 1/0
    "MYSTERY_CANDLE_WEEKLY",        # 周 K 单独分析 1/0
    "MYSTERY_CANDLE_LOOKBACK",      # 回溯窗口（根数）
    "MYSTERY_CANDLE_PATTERNS",      # 启用形态 code 逗号分隔，all=全部
)

CANDLE_DEFAULTS: Dict[str, str] = {
    "MYSTERY_CANDLE_ENABLED": "1",
    "MYSTERY_CANDLE_DAILY": "1",
    "MYSTERY_CANDLE_WEEKLY": "1",
    "MYSTERY_CANDLE_LOOKBACK": "60",
    "MYSTERY_CANDLE_PATTERNS": "all",
}

CANDLE_OVERRIDE_PATH: Path = resolve_override_path(
    "MYSTERY_CANDLE_OVERRIDE", "candlestick_override.json")


def load_candle_override() -> Dict[str, str]:
    """网页保存的稀疏覆盖层（只含显式设置项）。"""
    return load_override(CANDLE_OVERRIDE_PATH, CANDLE_ENV_KEYS)


def save_candle_override(opts: Dict[str, Any]) -> None:
    """保存网页表单：只存已知键、跳过 None/空串（保持稀疏语义）。"""
    clean: Dict[str, str] = {}
    for k, v in (opts or {}).items():
        if k not in CANDLE_ENV_KEYS or v is None:
            continue
        if isinstance(v, (list, tuple, set)):
            s = ",".join(str(x).strip() for x in v if str(x).strip()) or "all"
        else:
            s = str(v).strip()
        if s != "":
            clean[k] = s
    save_override(CANDLE_OVERRIDE_PATH, clean)


def clear_candle_override() -> None:
    """一键还原默认值：删除覆盖层文件。"""
    clear_override(CANDLE_OVERRIDE_PATH)


def candle_override_exists() -> bool:
    return CANDLE_OVERRIDE_PATH.is_file()


def candle_options_effective() -> Dict[str, str]:
    """实际生效的**稀疏**口径 = 覆盖层文件 + 显式 env（优先级递增）。"""
    out: Dict[str, str] = dict(load_candle_override())
    for k in CANDLE_ENV_KEYS:
        v = os.environ.get(k)
        if v is not None and str(v).strip() != "":
            out[k] = str(v).strip()
    return out


def candle_options_display() -> Dict[str, str]:
    """面板展示用**完整**生效值 = 生产默认 + 覆盖层 + env。"""
    out: Dict[str, str] = dict(CANDLE_DEFAULTS)
    out.update(candle_options_effective())
    return out


def candle_options_normalized() -> Dict[str, Any]:
    """归一化后的完整配置（service / Web / 缓存 tag 共用单一口径）。

    :return: ``{'enabled': bool, 'daily': bool, 'weekly': bool,
                'lookback': int, 'patterns': list[str]}``
    """
    from ..core.candlestick_patterns import PATTERN_CODES, resolve_enabled
    eff = candle_options_display()

    def _flag(key: str) -> bool:
        return str(eff.get(key, "1")).strip().lower() not in ("0", "false", "off", "no")

    try:
        lb = int(float(eff.get("MYSTERY_CANDLE_LOOKBACK", "60")))
    except (TypeError, ValueError):
        lb = 60
    lb = max(5, min(500, lb))
    raw = str(eff.get("MYSTERY_CANDLE_PATTERNS", "all")).strip()
    if not raw or raw.lower() in ("all", "*", "全部"):
        patterns = list(PATTERN_CODES)
    else:
        patterns = resolve_enabled([x.strip() for x in raw.split(",")])
    return {"enabled": _flag("MYSTERY_CANDLE_ENABLED"),
            "daily": _flag("MYSTERY_CANDLE_DAILY"),
            "weekly": _flag("MYSTERY_CANDLE_WEEKLY"),
            "lookback": lb, "patterns": patterns}


def candle_cache_tag() -> str:
    """W82：形态口径入分析缓存键（改任何一项必 miss，W73 同款护栏）。

    恒非空：首次上线即让旧缓存（无 |C[...] 后缀）整体失效一次，避免
    「改了勾选却仍读到不含形态字段的旧 payload」。
    """
    n = candle_options_normalized()
    sig = (f"E{int(n['enabled'])}|D{int(n['daily'])}|W{int(n['weekly'])}"
           f"|L{n['lookback']}|P{','.join(n['patterns'])}")
    return f"|C[{sig}]"


# ---------------------------------------------------------------------------
# W85：行业板块关注跟踪 + 板块分析（网页可勾选关注板块 / 相关个股数 / 一键还原）
# ---------------------------------------------------------------------------
# 键名即 env 名，网页覆盖层与 env 完全等价、显式 env 优先。
SECTOR_ENV_KEYS: tuple = (
    "MYSTERY_SECTOR_ENABLED",       # 板块分析总开关 1/0
    "MYSTERY_SECTOR_FOCUS",         # 关注板块：auto(跟自选股主行业) / all / 逗号分隔 ths_ 代码
    "MYSTERY_SECTOR_TOP_N",         # 每板块「强相关个股」展示数
    "MYSTERY_SECTOR_CORR_WINDOW",   # 相关性窗口（交易日）
    "MYSTERY_SECTOR_AUTO_MAX",      # auto 模式最多关注几个板块
)

SECTOR_DEFAULTS: Dict[str, str] = {
    "MYSTERY_SECTOR_ENABLED": "1",
    "MYSTERY_SECTOR_FOCUS": "auto",
    "MYSTERY_SECTOR_TOP_N": "8",
    "MYSTERY_SECTOR_CORR_WINDOW": "60",
    "MYSTERY_SECTOR_AUTO_MAX": "8",
}

SECTOR_OVERRIDE_PATH: Path = resolve_override_path(
    "MYSTERY_SECTOR_OVERRIDE", "sector_override.json")


def load_sector_override() -> Dict[str, str]:
    """网页保存的稀疏覆盖层（只含显式设置项）。"""
    return load_override(SECTOR_OVERRIDE_PATH, SECTOR_ENV_KEYS)


def save_sector_override(opts: Dict[str, Any]) -> None:
    """保存网页表单：只存已知键、跳过 None/空串（保持稀疏语义）。

    ``MYSTERY_SECTOR_FOCUS`` 可为 code 列表（自动逗号拼接）或字符串。
    """
    clean: Dict[str, str] = {}
    for k, v in (opts or {}).items():
        if k not in SECTOR_ENV_KEYS or v is None:
            continue
        if isinstance(v, (list, tuple, set)):
            s = ",".join(str(x).strip() for x in v if str(x).strip()) or "auto"
        else:
            s = str(v).strip()
        if s != "":
            clean[k] = s
    save_override(SECTOR_OVERRIDE_PATH, clean)


def clear_sector_override() -> None:
    """一键还原默认值：删除覆盖层文件。"""
    clear_override(SECTOR_OVERRIDE_PATH)


def sector_override_exists() -> bool:
    return SECTOR_OVERRIDE_PATH.is_file()


def sector_options_effective() -> Dict[str, str]:
    """实际生效的**稀疏**口径 = 覆盖层文件 + 显式 env（优先级递增）。"""
    out: Dict[str, str] = dict(load_sector_override())
    for k in SECTOR_ENV_KEYS:
        v = os.environ.get(k)
        if v is not None and str(v).strip() != "":
            out[k] = str(v).strip()
    return out


def sector_options_display() -> Dict[str, str]:
    """面板展示用**完整**生效值 = 生产默认 + 覆盖层 + env。"""
    out: Dict[str, str] = dict(SECTOR_DEFAULTS)
    out.update(sector_options_effective())
    return out


def sector_options_normalized() -> Dict[str, Any]:
    """归一化后的完整配置（Web / CLI / 日报 / 扫描共用单一口径）。

    :return: ``{'enabled': bool, 'focus': 'auto'|'all'|list[str],
                'top_n': int, 'corr_window': int, 'auto_max': int}``
    """
    def _flag(key: str) -> bool:
        return str(eff.get(key, "1")).strip().lower() not in (
            "0", "false", "off", "no")

    def _int(key: str, default: int, lo: int, hi: int) -> int:
        try:
            return max(lo, min(hi, int(float(eff.get(key, default)))))
        except (TypeError, ValueError):
            return default

    eff = sector_options_display()
    raw = str(eff.get("MYSTERY_SECTOR_FOCUS", "auto")).strip()
    if not raw or raw.lower() in ("auto", "自动", "跟随自选"):
        focus: Any = "auto"
    elif raw.lower() in ("all", "*", "全部"):
        focus = "all"
    else:
        focus = [x.strip() for x in raw.split(",") if x.strip()]
    return {
        "enabled": _flag("MYSTERY_SECTOR_ENABLED"),
        "focus": focus,
        "top_n": _int("MYSTERY_SECTOR_TOP_N", 8, 1, 30),
        "corr_window": _int("MYSTERY_SECTOR_CORR_WINDOW", 60, 20, 250),
        "auto_max": _int("MYSTERY_SECTOR_AUTO_MAX", 8, 1, 30),
    }


# ---------------------------------------------------------------------------
# W178：250 日线主升浪战法参数（独立页面可全部调节 + 一键还原）
# ---------------------------------------------------------------------------
# 键名 = env 名 = core.yearline_wave.DEFAULTS 的键（大写前缀区分）。
# Web 参数页 / CLI / 扫描 / 回测统一经此读取，覆盖层 + env 优先级同 wave3。
# core 层零 IO、不依赖 service 层，此处正常导入无循环。
try:
    from ..core.yearline_wave import DEFAULTS as _YL_DEFAULTS  # noqa: E402
except Exception:  # noqa: BLE001
    _YL_DEFAULTS = {}

YEARLINE_ENV_KEYS: tuple = ("MYSTERY_YEARLINE_ENABLED",) + tuple(
    "MYSTERY_YL_" + k for k in _YL_DEFAULTS
)

# Web 参数页表单元数据直接复用 core 单一来源（PARAM_FIELDS），避免口径漂移。
YEARLINE_DEFAULTS: Dict[str, str] = {"MYSTERY_YEARLINE_ENABLED": "1"}
for _k, _v in _YL_DEFAULTS.items():
    YEARLINE_DEFAULTS["MYSTERY_YL_" + _k] = str(_v)

YEARLINE_OVERRIDE_PATH: Path = resolve_override_path(
    "MYSTERY_YEARLINE_OVERRIDE", "yearline_wave_override.json")


def load_yearline_override() -> Dict[str, str]:
    return load_override(YEARLINE_OVERRIDE_PATH, YEARLINE_ENV_KEYS)


def save_yearline_override(opts: Dict[str, Any]) -> None:
    """保存网页表单：只存已知键、跳过空串（保持稀疏语义；0/false 合法要保留）。"""
    clean: Dict[str, str] = {}
    for k, v in (opts or {}).items():
        if k not in YEARLINE_ENV_KEYS or v is None:
            continue
        s = str(v).strip()
        if s != "":
            clean[k] = s
    save_override(YEARLINE_OVERRIDE_PATH, clean)


def clear_yearline_override() -> None:
    clear_override(YEARLINE_OVERRIDE_PATH)


def yearline_override_exists() -> bool:
    return YEARLINE_OVERRIDE_PATH.is_file()


def yearline_options_effective() -> Dict[str, str]:
    """实际生效的稀疏口径 = 覆盖层 + env（env 优先）。"""
    out: Dict[str, str] = dict(load_yearline_override())
    for k in YEARLINE_ENV_KEYS:
        v = os.environ.get(k)
        if v is not None and str(v).strip() != "":
            out[k] = str(v).strip()
    return out


def yearline_options_display() -> Dict[str, str]:
    """面板展示用完整生效值 = 代码默认 + 覆盖层 + env。"""
    out = dict(YEARLINE_DEFAULTS)
    out.update(yearline_options_effective())
    return out


def yearline_options_params() -> Dict[str, Any]:
    """转给 core.evaluate 的稀疏参数 dict（去掉 MYSTERY_YL_ 前缀 / 开关键）。

    数值键转 float/int 由 core 内部做（_p 返回原值），这里只做键名映射，
    保持字符串值（core 里 _p/int/float 会安全转换）。布尔开关不进 params。
    """
    eff = yearline_options_effective()
    out: Dict[str, Any] = {}
    prefix = "MYSTERY_YL_"
    for k, v in eff.items():
        if k.startswith(prefix):
            out[k[len(prefix):]] = v
    return out



# ============================================================================
# W230：缠论结构开关 / 混合分开关 的网页覆盖层（env > override > config.yaml）
# 与 candle 同构：稀疏 dict、原子写、一键还原=删文件。
# ============================================================================
CHAN_ENV_KEYS: tuple = (
    "MYSTERY_CHAN_ENABLED",   # 缠论结构展示 1/0
    "MYSTERY_CHAN_SCORE",     # 混合分 1/0
)
CHAN_DEFAULTS: Dict[str, str] = {
    "MYSTERY_CHAN_ENABLED": "1",
    "MYSTERY_CHAN_SCORE": "0",
}
CHAN_OVERRIDE_PATH: Path = resolve_override_path(
    "MYSTERY_CHAN_OVERRIDE", "chan_override.json")


def load_chan_override() -> Dict[str, str]:
    return load_override(CHAN_OVERRIDE_PATH, CHAN_ENV_KEYS)


def save_chan_override(opts: Dict[str, Any]) -> None:
    clean: Dict[str, str] = {}
    for k, v in (opts or {}).items():
        if k not in CHAN_ENV_KEYS or v is None:
            continue
        sv = str(v).strip().lower()
        if sv in ("1", "true", "on", "yes"):
            sv = "1"
        elif sv in ("0", "false", "off", "no"):
            sv = "0"
        if sv:
            clean[k] = sv
    save_override(CHAN_OVERRIDE_PATH, clean)


def clear_chan_override() -> None:
    clear_override(CHAN_OVERRIDE_PATH)


def chan_override_exists() -> bool:
    return CHAN_OVERRIDE_PATH.is_file()


def chan_options_effective() -> Dict[str, str]:
    """实际生效的稀疏口径 = 覆盖层文件 + 显式 env（env 优先级更高）。"""
    out: Dict[str, str] = dict(load_chan_override())
    for k in CHAN_ENV_KEYS:
        if k in os.environ and os.environ[k] != "":
            out[k] = str(os.environ[k]).strip()
    return out


def chan_options_display() -> Dict[str, str]:
    """面板展示用完整生效值 = 默认 + 覆盖层 + env。"""
    out: Dict[str, str] = dict(CHAN_DEFAULTS)
    out.update(chan_options_effective())
    return out


# ---- W573：盘中金叉死叉判断配置（MACD / MA快线慢线交叉）----
MINUTE_ENV_KEYS = [
    "MYSTERY_MIN30_CROSS_MODE",   # macd | ma
    "MYSTERY_MIN30_MA_FAST",      # 快线周期，默认5
    "MYSTERY_MIN30_MA_SLOW",      # 慢线周期，默认10
    "MYSTERY_MIN30_MA_DEADZONE",  # 死区相对比例，默认0.002(0.2%)
    "MYSTERY_MIN30_NOTIFY_COOLDOWN_MIN",  # W595 同向通知冷却(分钟)，默认120
]
MINUTE_DEFAULTS: Dict[str, str] = {
    "MYSTERY_MIN30_CROSS_MODE": "macd",
    "MYSTERY_MIN30_MA_FAST": "5",
    "MYSTERY_MIN30_MA_SLOW": "10",
    "MYSTERY_MIN30_MA_DEADZONE": "0.002",
    "MYSTERY_MIN30_NOTIFY_COOLDOWN_MIN": "120",
}
def _minute_override_path() -> Path:
    """W573：盘中配置由 Web(Rust) 写入 cfg_meta.override_dir
    (/home/ubuntu/stock/czsc_mi/data)。Python 侧必须与之一致，否则
    cron 读不到网页保存的值。优先级：显式 env > czsc_mi/data > 包目录 data。"""
    raw = (os.environ.get("MYSTERY_MIN30_OVERRIDE") or "").strip()
    if raw:
        return Path(raw)
    candidates = [
        Path("/home/ubuntu/stock/czsc_mi/data/minute_override.json"),
        Path("/home/ubuntu/stock/mystery-runtime/data/minute_override.json"),
        RUNTIME_OVERRIDE_DIR / "minute_override.json",
    ]
    for c in candidates:
        if c.exists():
            return c
    # 都不存在时返回 Rust 写入的主路径（Web save 会创建它）
    return candidates[0]


MINUTE_OVERRIDE_PATH: Path = _minute_override_path()


def load_minute_override() -> Dict[str, str]:
    return load_override(MINUTE_OVERRIDE_PATH, MINUTE_ENV_KEYS)


def save_minute_override(opts: Dict[str, Any]) -> None:
    clean: Dict[str, str] = {}
    for k, v in (opts or {}).items():
        if k not in MINUTE_ENV_KEYS or v is None:
            continue
        val = str(v).strip()
        if val != "":
            clean[k] = val
    save_override(MINUTE_OVERRIDE_PATH, clean)


def clear_minute_override() -> None:
    clear_override(MINUTE_OVERRIDE_PATH)


def minute_override_exists() -> bool:
    return MINUTE_OVERRIDE_PATH.is_file()


def minute_options_effective() -> Dict[str, str]:
    """实际生效 = 覆盖层文件 + 显式 env（env 优先）。"""
    out: Dict[str, str] = dict(load_minute_override())
    for k in MINUTE_ENV_KEYS:
        v = os.environ.get(k)
        if v is not None and str(v).strip() != "":
            out[k] = str(v).strip()
    return out


def minute_cross_options() -> Dict[str, object]:
    """供 minute_macd 使用的规范化配置：mode/fast/slow/deadzone_rel。"""
    eff = minute_options_effective()
    mode = str(eff.get("MYSTERY_MIN30_CROSS_MODE", "macd")).strip().lower()
    if mode not in ("macd", "ma"):
        mode = "macd"
    try:
        fast = int(float(eff.get("MYSTERY_MIN30_MA_FAST", "5")))
    except (ValueError, TypeError):
        fast = 5
    try:
        slow = int(float(eff.get("MYSTERY_MIN30_MA_SLOW", "10")))
    except (ValueError, TypeError):
        slow = 10
    try:
        dz = float(eff.get("MYSTERY_MIN30_MA_DEADZONE", "0.002"))
    except (ValueError, TypeError):
        dz = 0.002
    try:
        cooldown = int(float(eff.get("MYSTERY_MIN30_NOTIFY_COOLDOWN_MIN", "120")))
    except (ValueError, TypeError):
        cooldown = 120
    return {"mode": mode, "fast": max(1, fast), "slow": max(2, slow),
            "deadzone_rel": max(0.0, dz), "cooldown_min": max(0, cooldown)}


# ---- W587：年线滤网评分规则（hard 一票否决 / distance 距离扣分 / off 关闭）----
YLFILTER_ENV_KEYS: tuple = (
    "MYSTERY_YLFILTER_MODE",        # hard | distance | off
    "MYSTERY_YLFILTER_PER_PCT",     # 每偏离 1% 扣分，默认 1
    "MYSTERY_YLFILTER_CAP",         # 扣分上限（0=不封顶）
    "MYSTERY_YLFILTER_MA_PERIOD",   # 基准均线周期，默认 250
    # W590：7 项扣分各自的比例系数（0..1，默认 1 = 与 W587 现状一致）
    "MYSTERY_YLFILTER_W_CLOSE_BASE",  # ①收盘价/基准均线
    "MYSTERY_YLFILTER_W_CLOSE_MA60",  # ②收盘价/MA60
    "MYSTERY_YLFILTER_W_MA5_BASE",    # ③MA5/基准
    "MYSTERY_YLFILTER_W_MA10_BASE",   # ④MA10/基准
    "MYSTERY_YLFILTER_W_MA20_BASE",   # ⑤MA20/基准
    "MYSTERY_YLFILTER_W_MA60_BASE",   # ⑥MA60/基准
    "MYSTERY_YLFILTER_W_BULL",        # ⑦均线多头倒挂
)
YLFILTER_WEAK_KEYS: tuple = (
    "MYSTERY_YLFILTER_W_CLOSE_BASE", "MYSTERY_YLFILTER_W_CLOSE_MA60",
    "MYSTERY_YLFILTER_W_MA5_BASE", "MYSTERY_YLFILTER_W_MA10_BASE",
    "MYSTERY_YLFILTER_W_MA20_BASE", "MYSTERY_YLFILTER_W_MA60_BASE",
    "MYSTERY_YLFILTER_W_BULL",
)
YLFILTER_DEFAULTS: Dict[str, str] = {
    "MYSTERY_YLFILTER_MODE": "hard",
    "MYSTERY_YLFILTER_PER_PCT": "1",
    "MYSTERY_YLFILTER_CAP": "0",
    "MYSTERY_YLFILTER_MA_PERIOD": "250",
    "MYSTERY_YLFILTER_W_CLOSE_BASE": "1",
    "MYSTERY_YLFILTER_W_CLOSE_MA60": "1",
    "MYSTERY_YLFILTER_W_MA5_BASE": "1",
    "MYSTERY_YLFILTER_W_MA10_BASE": "1",
    "MYSTERY_YLFILTER_W_MA20_BASE": "1",
    "MYSTERY_YLFILTER_W_MA60_BASE": "1",
    "MYSTERY_YLFILTER_W_BULL": "1",
}
def _yearline_filter_override_path() -> Path:
    """W587：年线滤网规则由 Web(Rust) 写入 cfg_meta.override_dir
    (/home/ubuntu/stock/czsc_mi/data)。Python 侧（后台扫描 CLI）必须与之一致，
    否则网页保存的配置 Python 读不到、只有 Rust 实时路径生效。
    优先级：显式 env > czsc_mi/data > mystery-runtime/data > 包目录 data。"""
    raw = (os.environ.get("MYSTERY_YEARLINE_FILTER_OVERRIDE") or "").strip()
    if raw:
        return Path(raw)
    candidates = [
        Path("/home/ubuntu/stock/czsc_mi/data/yearline_filter_override.json"),
        Path("/home/ubuntu/stock/mystery-runtime/data/yearline_filter_override.json"),
        RUNTIME_OVERRIDE_DIR / "yearline_filter_override.json",
    ]
    for c in candidates:
        if c.exists():
            return c
    # 都不存在时返回 Rust 写入的主路径（Web save 会创建它）
    return candidates[0]


YLFILTER_OVERRIDE_PATH: Path = _yearline_filter_override_path()


def load_yearline_filter_override() -> Dict[str, str]:
    return load_override(YLFILTER_OVERRIDE_PATH, YLFILTER_ENV_KEYS)


def save_yearline_filter_override(opts: Dict[str, Any]) -> None:
    clean: Dict[str, str] = {}
    for k, v in (opts or {}).items():
        if k not in YLFILTER_ENV_KEYS or v is None:
            continue
        val = str(v).strip()
        if val != "":
            clean[k] = val
    save_override(YLFILTER_OVERRIDE_PATH, clean)


def clear_yearline_filter_override() -> None:
    clear_override(YLFILTER_OVERRIDE_PATH)


def yearline_filter_override_exists() -> bool:
    return YLFILTER_OVERRIDE_PATH.is_file()


def yearline_filter_options_effective() -> Dict[str, str]:
    """实际生效 = 覆盖层文件 + 显式 env（env 优先）。"""
    out: Dict[str, str] = dict(load_yearline_filter_override())
    for k in YLFILTER_ENV_KEYS:
        v = os.environ.get(k)
        if v is not None and str(v).strip() != "":
            out[k] = str(v).strip()
    return out


def yearline_filter_options_display() -> Dict[str, str]:
    out: Dict[str, str] = dict(YLFILTER_DEFAULTS)
    out.update(yearline_filter_options_effective())
    return out


def yearline_filter_cfg() -> Dict[str, Any]:
    """供评分层使用的规范化配置：mode / per_pct / cap / ma_period + W590 七项比例。"""
    eff = yearline_filter_options_display()
    mode = str(eff.get("MYSTERY_YLFILTER_MODE", "hard")).strip().lower()
    if mode not in ("hard", "distance", "off"):
        mode = "hard"
    try:
        per_pct = float(eff.get("MYSTERY_YLFILTER_PER_PCT", "1"))
    except (ValueError, TypeError):
        per_pct = 1.0
    try:
        cap = float(eff.get("MYSTERY_YLFILTER_CAP", "0"))
    except (ValueError, TypeError):
        cap = 0.0
    try:
        ma_period = int(float(eff.get("MYSTERY_YLFILTER_MA_PERIOD", "250")))
    except (ValueError, TypeError):
        ma_period = 250
    out: Dict[str, Any] = {"mode": mode, "per_pct": max(0.0, per_pct),
                           "cap": max(0.0, cap), "ma_period": max(20, min(250, ma_period))}
    # W590：7 项扣分比例（0..1，默认 1），非法值回退 1
    # MYSTERY_YLFILTER_W_CLOSE_BASE -> w_close_base
    for k in YLFILTER_WEAK_KEYS:
        try:
            w = float(eff.get(k, "1"))
        except (ValueError, TypeError):
            w = 1.0
        out[k.replace("MYSTERY_YLFILTER_", "").lower()] = max(0.0, min(1.0, w))
    return out


__all__ = [
    "RUNTIME_OVERRIDE_DIR", "resolve_override_path",
    "load_override", "save_override", "clear_override",
    "SCAN_WAVE3_ENV_KEYS", "SCAN_WAVE3_DEFAULTS", "SCAN_WAVE3_FIELDS",
    "SCAN_WAVE3_OVERRIDE_PATH",
    "load_scan_wave3_override", "save_scan_wave3_override",
    "clear_scan_wave3_override", "scan_wave3_override_exists",
    "scan_wave3_options_effective", "scan_wave3_options_display",
    "scan_wave3_mode",
    "CANDLE_ENV_KEYS", "CANDLE_DEFAULTS", "CANDLE_OVERRIDE_PATH",
    "load_candle_override", "save_candle_override", "clear_candle_override",
    "candle_override_exists", "candle_options_effective",
    "candle_options_display", "candle_options_normalized", "candle_cache_tag",
    "CHAN_ENV_KEYS", "CHAN_DEFAULTS", "CHAN_OVERRIDE_PATH",
    "load_chan_override", "save_chan_override", "clear_chan_override",
    "chan_override_exists", "chan_options_effective", "chan_options_display",
    "SECTOR_ENV_KEYS", "SECTOR_DEFAULTS", "SECTOR_OVERRIDE_PATH",
    "load_sector_override", "save_sector_override", "clear_sector_override",
    "sector_override_exists", "sector_options_effective",
    "sector_options_display", "sector_options_normalized",
    "YEARLINE_ENV_KEYS", "YEARLINE_DEFAULTS", "YEARLINE_OVERRIDE_PATH",
    "load_yearline_override", "save_yearline_override", "clear_yearline_override",
    "yearline_override_exists", "yearline_options_effective",
    "yearline_options_display", "yearline_options_params",
    "MINUTE_ENV_KEYS", "MINUTE_DEFAULTS", "MINUTE_OVERRIDE_PATH",
    "load_minute_override", "save_minute_override", "clear_minute_override",
    "minute_override_exists", "minute_options_effective", "minute_cross_options",
    "YLFILTER_ENV_KEYS", "YLFILTER_WEAK_KEYS", "YLFILTER_DEFAULTS", "YLFILTER_OVERRIDE_PATH",
    "load_yearline_filter_override", "save_yearline_filter_override",
    "clear_yearline_filter_override", "yearline_filter_override_exists",
    "yearline_filter_options_effective", "yearline_filter_options_display",
    "yearline_filter_cfg",
]

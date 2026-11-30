#!/usr/bin/env python3
# -*- coding: utf-8 -*-
"""config_panel.py — Rust server 复用的「运行时配置覆盖层」读写桥接。

设计原则：口径单一来源。所有字段元数据/默认值/生效值/原子写全部调用原版
``mystery.services.runtime_settings`` 与 ``mystery.services.analyze`` 的函数，
本脚本不重复定义任何口径，只做 JSON 聚合 + 白名单分发 + 备份留痕。

子命令：
  overview                          聚合 5 组配置的 fields/display/defaults/exists
  save <group> <json-opts> <bkdir>  保存（原版 save_*_override 原子写），写前备份
  reset <group> <bkdir>             一键还原（原版 clear_*_override），写前备份

stdout 恒为单行 JSON：{"ok": bool, "data": ..., "error": ...}
"""
import json
import sys
import shutil
from pathlib import Path
from datetime import datetime

from mystery.services import runtime_settings as rts
from mystery.services import analyze as A

GROUPS = ("resonance", "wave3", "candle", "sector", "yearline", "chan")


def _clean(d):
    return {k: v for k, v in (d or {}).items() if v is not None}


def _fields(fields):
    """字段元数据序列化：[[key, label, kind, extra], ...]。"""
    out = []
    for f in fields:
        key, label, kind, extra = f[0], f[1], f[2], f[3]
        try:
            ext = list(extra)
        except TypeError:
            ext = extra
        out.append([key, label, kind, ext])
    return out


def _yearline_fields():
    """展平 core.yearline_wave.PARAM_FIELDS（分组结构）为扁平字段元数据。

    每项：[key, label, kind, extra]；key = MYSTERY_YL_ + 短名；
    kind: int/float→number，str→text；extra=[min, max, step] 或 []。
    """
    try:
        from mystery.core import yearline_wave as yw
        out = []
        for _gname, fields in yw.PARAM_FIELDS:
            for f in fields:
                key, label, ftype, mn, mx, step, help_text = f[0], f[1], f[2], f[3], f[4], f[5], f[6]
                kind = "number" if ftype in ("int", "float") else "text"
                extra = [mn, mx, step] if kind == "number" else []
                out.append(["MYSTERY_YL_" + key, label, kind, extra])
        return out
    except Exception:  # noqa: BLE001
        return []


def do_overview():
    data = {
        "resonance": {
            "display": _clean(A.resonance_options_effective()),
            "defaults": _clean(A.resonance_options_default()),
            "exists": A.resonance_override_exists(),
            "fields": _fields(A.RESONANCE_FIELDS),
        },
        "wave3": {
            "display": _clean(rts.scan_wave3_options_display()),
            "defaults": _clean(rts.SCAN_WAVE3_DEFAULTS),
            "exists": rts.scan_wave3_override_exists(),
            "fields": _fields(rts.SCAN_WAVE3_FIELDS),
        },
        "candle": {
            "display": _clean(rts.candle_options_display()),
            "defaults": _clean(rts.CANDLE_DEFAULTS),
            "exists": rts.candle_override_exists(),
            # 原版 candle 表单字段散在 system.py，用已知 env 键顺序作为标签基线
            "fields": [
                ["MYSTERY_CANDLE_ENABLED", "形态分析总开关", "select", ["1", "0"]],
                ["MYSTERY_CANDLE_DAILY", "日K形态分析", "select", ["1", "0"]],
                ["MYSTERY_CANDLE_WEEKLY", "周K形态分析", "select", ["1", "0"]],
                ["MYSTERY_CANDLE_LOOKBACK", "回溯窗口(根)", "number", [5, 500, 5]],
                ["MYSTERY_CANDLE_PATTERNS", "启用形态(all=全部)", "text", []],
            ],
        },
        "sector": {
            "display": _clean(rts.sector_options_display()),
            "defaults": _clean(rts.SECTOR_DEFAULTS),
            "exists": rts.sector_override_exists(),
            "fields": [
                ["MYSTERY_SECTOR_ENABLED", "板块分析总开关", "select", ["1", "0"]],
                ["MYSTERY_SECTOR_FOCUS", "关注板块(auto/all/ths_代码)", "text", []],
                ["MYSTERY_SECTOR_TOP_N", "强相关个股展示数", "number", [1, 50, 1]],
                ["MYSTERY_SECTOR_CORR_WINDOW", "相关性窗口(交易日)", "number", [10, 500, 10]],
                ["MYSTERY_SECTOR_AUTO_MAX", "auto最多关注板块数", "number", [1, 50, 1]],
            ],
        },
        "yearline": {
            "display": _clean(rts.yearline_options_display()),
            "defaults": _clean(rts.YEARLINE_DEFAULTS),
            "exists": rts.yearline_override_exists(),
            "fields": _yearline_fields(),
        },
        "chan": {
            "display": _clean(rts.chan_options_display()),
            "defaults": _clean(rts.CHAN_DEFAULTS),
            "exists": rts.chan_override_exists(),
            "fields": [
                ["MYSTERY_CHAN_ENABLED", "缠论结构展示开关", "select", ["1", "0"]],
                ["MYSTERY_CHAN_SCORE", "混合分开关", "select", ["1", "0"]],
            ],
        },
    }
    return {"ok": True, "data": data, "error": ""}


OVERRIDE_PATHS = {
    "resonance": lambda: A.RESONANCE_OVERRIDE_PATH,
    "wave3": lambda: rts.SCAN_WAVE3_OVERRIDE_PATH,
    "candle": lambda: rts.CANDLE_OVERRIDE_PATH,
    "sector": lambda: rts.SECTOR_OVERRIDE_PATH,
    "yearline": lambda: rts.YEARLINE_OVERRIDE_PATH,
    "chan": lambda: rts.CHAN_OVERRIDE_PATH,
}

SAVE_FN = {
    "resonance": A.save_resonance_override,
    "wave3": rts.save_scan_wave3_override,
    "candle": rts.save_candle_override,
    "sector": rts.save_sector_override,
    "yearline": rts.save_yearline_override,
    "chan": rts.save_chan_override,
}
CLEAR_FN = {
    "resonance": A.clear_resonance_override,
    "wave3": rts.clear_scan_wave3_override,
    "candle": rts.clear_candle_override,
    "sector": rts.clear_sector_override,
    "yearline": rts.clear_yearline_override,
    "chan": rts.clear_chan_override,
}


def _backup(group, bkdir):
    """写前把当前覆盖层文件（若存在）复制到备份目录，带时间戳。"""
    path = OVERRIDE_PATHS[group]()
    backup = ""
    try:
        if path.is_file():
            bd = Path(bkdir)
            bd.mkdir(parents=True, exist_ok=True)
            stamp = datetime.now().strftime("%Y%m%d-%H%M%S-%f")
            dst = bd / f"{group}_{stamp}.json"
            shutil.copy2(str(path), str(dst))
            backup = str(dst)
    except Exception as exc:  # noqa: BLE001
        return None, f"备份失败: {exc}"
    return backup, ""


def do_save(group, opts, bkdir):
    if group not in GROUPS:
        return {"ok": False, "data": {}, "error": f"未知 group: {group}"}
    if not isinstance(opts, dict):
        return {"ok": False, "data": {}, "error": "opts 必须是对象"}
    backup, err = _backup(group, bkdir)
    if err:
        return {"ok": False, "data": {}, "error": err}
    try:
        SAVE_FN[group](opts)
    except Exception as exc:  # noqa: BLE001
        return {"ok": False, "data": {}, "error": f"保存失败: {exc}"}
    return {"ok": True, "data": {"group": group, "backup": backup,
                                 "saved_keys": sorted(str(k) for k in opts.keys())}, "error": ""}


def do_reset(group, bkdir):
    if group not in GROUPS:
        return {"ok": False, "data": {}, "error": f"未知 group: {group}"}
    backup, err = _backup(group, bkdir)
    if err:
        return {"ok": False, "data": {}, "error": err}
    try:
        CLEAR_FN[group]()
    except Exception as exc:  # noqa: BLE001
        return {"ok": False, "data": {}, "error": f"还原失败: {exc}"}
    return {"ok": True, "data": {"group": group, "backup": backup}, "error": ""}


def main():
    try:
        cmd = sys.argv[1]
        if cmd == "overview":
            result = do_overview()
        elif cmd == "save":
            result = do_save(sys.argv[2], json.loads(sys.argv[3]), sys.argv[4])
        elif cmd == "reset":
            result = do_reset(sys.argv[2], sys.argv[3])
        else:
            result = {"ok": False, "data": {}, "error": f"未知命令: {cmd}"}
    except Exception as exc:  # noqa: BLE001
        result = {"ok": False, "data": {}, "error": str(exc)}
    sys.stdout.write(json.dumps(result, ensure_ascii=False))


if __name__ == "__main__":
    main()

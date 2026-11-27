#!/usr/bin/env python3
"""sync_major_indexes — 强制在线刷新 8 只宽基指数日K并回写 SQLite。

背景：宽基指数不在个股日线同步链路里，fetch_index 的「允许 3 天滞后」
豁免会让库内旧日期一直沿用、永不联网更新（大盘指数研判日期陈旧）。
本脚本每日收盘后强制走 fuyao index-historical 在线取数并 upsert 回库，
幂等安全。供 cron 调用；失败逐只记录、不致命。

W183：同步逻辑已上移到 mystery.services.sync.sync_major_indexes（单一实现），
扫描前统一预检与 cron 均调用同一函数；本脚本仅作 CLI 薄封装（force=True）。
"""
from __future__ import annotations

import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
sys.path.insert(0, str(ROOT))

from mystery.services.sync import sync_major_indexes  # noqa: E402


def main() -> int:
    out = sync_major_indexes(force=True)
    ok = int(out.get('synced') or 0)
    total = int(out.get('indexes') or 0)
    print(f"指数同步完成: {ok}/{total} 只成功"
          f"（库最低 {out.get('db_min') or '-'}，参照 {out.get('latest') or '-'}）")
    return 0 if ok >= max(1, total // 2) else 1


if __name__ == '__main__':
    sys.exit(main())

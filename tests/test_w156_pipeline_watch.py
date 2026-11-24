# -*- coding: utf-8 -*-
"""守卫：daily_pipeline.sh 必含 W156 watch check 步骤，且不阻塞主流程。"""
from pathlib import Path

# 从测试文件自身位置推导仓库根（tests/ 的上一级），兼容 zz/O1/O2/ALT 任意布局
ROOT = Path(__file__).resolve().parents[1]
PIPE = ROOT / "scripts" / "daily_pipeline.sh"

def test_pipeline_has_watch_check():
    s = PIPE.read_text(encoding="utf-8")
    assert "czsc-mi watch check" in s, "pipeline 缺少 watch check 调用"
    assert "RUN_WATCH_CHECK" in s, "缺少开关 RUN_WATCH_CHECK"
    assert "不阻塞主流程" in s

def test_watch_check_is_non_blocking():
    s = PIPE.read_text(encoding="utf-8")
    # watch check 用 if ...; then 包住，失败只记日志不 exit
    seg = s.split("W156 定制观测条件检测", 1)[1].split("fi", 1)[0]
    assert "czsc-mi watch check" in seg
    assert "exit" not in seg, "watch check 不应 exit 中断主流程"

def test_watch_check_after_sync():
    s = PIPE.read_text(encoding="utf-8")
    assert s.index("czsc-mi sync") < s.index("czsc-mi watch check") < s.index("✅ 完成")

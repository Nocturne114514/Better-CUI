"""检查静态查看器的 1440×900 离屏截图与内置 SDXL 用例的可见像素。仅读取两个文件。"""
import argparse
from pathlib import Path

import numpy as np
from PIL import Image


def compare(source: Path, screenshot: Path) -> None:
    with Image.open(source) as original, Image.open(screenshot) as render:
        if original.size != (1024, 1024) or render.size != (1440, 900):
            raise ValueError("Expected 1024x1024 output and a 1440x900 viewer snapshot")
        src = np.asarray(original.convert("RGB"))
        frame = np.asarray(render.convert("RGB"))

    # 视口边界由左右留白确定，不能通过删除不匹配的像素行来猜测边界。
    # 只比较完全不透明的内置静物图，工具栏和帮助栏不属于图片。
    bg = np.array([18, 20, 25])
    rows = np.flatnonzero(np.all(frame[:, [150, 1289]] == bg, axis=(1, 2)))
    if len(rows) < 750 or np.any(np.diff(rows) != 1):
        raise AssertionError("Unexpected viewer background or clipping")
    y, x = int(rows[0]), (1440 - 1024) // 2
    # 目标图片居中且原点对齐物理像素。奇数高度时两个取整方向均可能出现。
    top = (1024 - len(rows)) // 2
    actual = frame[rows, x:x + 1024]
    candidates = {top, 1024 - len(rows) - top}
    errors = {k: int(np.any(src[k:k + len(rows)] != actual, axis=2).sum()) for k in candidates}
    offset = min(errors, key=errors.get)
    print(f"viewer_origin={x},{y} source_top={offset} rows={len(rows)} "
          f"visible_rgb_pixels={len(rows)*1024} changed={errors[offset]}")
    if errors[offset]:
        raise AssertionError("Visible RGB pixels differ from the original")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("source", type=Path)
    parser.add_argument("screenshot", type=Path)
    args = parser.parse_args()
    compare(args.source, args.screenshot)

"""生成导演台第二段无声合成片。仅制作测试素材时使用 FFmpeg。"""
from pathlib import Path
import subprocess
from vfr import frame, WIDTH, HEIGHT


def make():
    # 与 timing.mp4 使用相同的五位格子编码。背景改为红褐色，用于检测
    # 同一帧号、不同视频切换时上一段的解码结果是否被错误复用。
    data = bytearray()
    for i in range(16):
        image = frame(i)
        data.extend(image.replace(bytes((20,31,48)), bytes((125,41,26))))
    out = Path(__file__).resolve().parents[2] / "examples" / "timing-b.mp4"
    subprocess.run(["ffmpeg", "-v", "error", "-n", "-f", "rawvideo",
                    "-pixel_format", "rgb24", "-video_size", f"{WIDTH}x{HEIGHT}",
                    "-framerate", "10", "-i", "pipe:0", "-pix_fmt", "yuv420p",
                    "-c:v", "libx264", "-g", "8", "-bf", "2", "-an", str(out)],
                   input=data, check=True)


if __name__ == "__main__":
    make()

"""生成三段带轻微运动、两个硬切的静音 H.264 测试片。无需外部素材。"""
from pathlib import Path
import subprocess


def frame(index):
    color = (36, 59, 146) if index < 20 else (245, 121, 29) if index < 44 else (20, 188, 128)
    rows = bytearray(bytes(color) * (320 * 176))
    for y in range(79, 97):
        start = (320*y + 24 + index*3)*3
        rows[start:start+36*3] = bytes([255, 255, 255])*36
    return rows


if __name__ == "__main__":
    out = Path(__file__).resolve().parents[2] / "examples/shot-demo.mp4"
    subprocess.run(["ffmpeg","-v","error","-n","-f","rawvideo","-pixel_format","rgb24",
                    "-video_size","320x176","-framerate","12","-i","pipe:0","-pix_fmt","yuv420p",
                    "-c:v","libx264","-g","12","-bf","2","-an",str(out)],
                   input=b"".join(frame(i) for i in range(72)),check=True)

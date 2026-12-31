"""生成带帧号和短脉冲的合成样片。FFmpeg 仅用于制作与交叉检查，Rust 播放不需要它。"""
import argparse
import array
import json
import math
import subprocess
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
WIDTH, HEIGHT = 320, 176
# 以 10 ms 为单位。不同长度的保持帧、跨 GOP 边界和短尾帧。
PTS = [0, 7, 30, 34, 46, 72, 78, 95, 100, 109, 130, 148, 165, 194, 200, 204, 207, 211, 224, 239, 248]
RATE = 48000
PULSES = [30, 100, 165, 224]


def frame(index):
    # 左上角五个黑白格是独立于时间戳的帧号。固定采样格心，避开色度插值边沿。
    rgb = bytearray()
    for y in range(HEIGHT):
        for x in range(WIDTH):
            color = (20, 31, 48)
            if 24 <= y < 52 and 24 <= x < 244:
                color = (242, 247, 254) if index & (1 << ((x-24)//44)) else (50, 69, 93)
            if 94 <= y <= 106 and 24 <= x < 296:
                color = (86, 216, 190) if x < 24 + 272*index/len(PTS) else (42, 61, 79)
            if 126 <= y <= 150 and 24 <= x < 296 and PTS[index] in PULSES:
                color = (250, 176, 98)
            rgb.extend(color)
    return rgb


def make(folder, label, b_frames, delay=0):
    path = folder / (label + ".mp4")
    # 原始 PCM 是独立时标，在四次橙色闪烁开始时各插入一次短脉冲。
    samples = array.array("h", [0]) * (RATE*5//2)
    for pulse in PULSES:
        for i in range(96):
            samples[pulse*480+i] = round(9000 * math.sin(i*math.pi/8) * math.sin(i*math.pi/96))
    if sys.byteorder != "little":
        samples.byteswap()
    audio = folder / (label + ".pcm")
    with audio.open("xb") as out:
        samples.tofile(out)
    expr = "+".join(f"{pts}*eq(N,{i})" for i, pts in enumerate(PTS))
    cmd = ["ffmpeg", "-v", "error", "-n", "-f", "rawvideo", "-pixel_format", "rgb24",
           "-video_size", f"{WIDTH}x{HEIGHT}", "-framerate", "100", "-i", "pipe:0",
           "-f", "s16le", "-ar", str(RATE), "-ac", "1", "-i", str(audio),
           "-vf", f"setpts='{expr}'", "-fps_mode", "passthrough",
           "-pix_fmt", "yuv420p", "-c:v", "libx264", "-bf", str(b_frames), "-g", "8",
           "-x264-params", "scenecut=0:b-adapt=0:open-gop=0", "-video_track_timescale", "10000",
           "-af", f"asetpts=PTS+{delay}/TB", "-c:a", "aac", "-b:a", "128k", "-movflags", "+faststart", str(path)]
    subprocess.run(cmd, input=b"".join(frame(i) for i in range(len(PTS))), check=True)
    audio.unlink()
    return path


def verify(path, b_frames, delayed):
    """用独立解码结果核对时间、画面格心和脉冲阈值。任何一项不一致都返回非零。"""
    meta = json.loads(subprocess.check_output([
        "ffprobe", "-v", "error", "-select_streams", "v:0", "-show_frames", "-show_streams",
        "-show_entries", "stream=duration:frame=best_effort_timestamp_time,pict_type",
        "-of", "json", str(path)]))
    rows = meta["frames"]
    if [float(r["best_effort_timestamp_time"]) for r in rows] != [t/100 for t in PTS]:
        raise ValueError(f"{path}: 帧时间不符")
    if float(meta["streams"][0]["duration"]) != 2.49 or any(
            r["pict_type"] == "B" for r in rows) != bool(b_frames):
        raise ValueError(f"{path}: 时长或 B 帧不符")
    cmd = ["ffmpeg", "-v", "error", "-hwaccel", "none", "-i", str(path)]
    raw = subprocess.check_output(cmd + ["-map", "0:v:0", "-fps_mode", "passthrough",
                                         "-pix_fmt", "rgb24", "-f", "rawvideo", "pipe:1"])
    if len(raw) != WIDTH*HEIGHT*3*len(rows):
        raise ValueError(f"{path}: 图像数不符")
    for i, tick in enumerate(PTS):
        offset = i*WIDTH*HEIGHT
        marker = sum(int(raw[3*(offset+36*WIDTH+46+j*44)] > 140) << j for j in range(5))
        flash = raw[3*(offset+140*WIDTH+80)] > 180
        if marker != i or flash != (tick in PULSES):
            raise ValueError(f"{path}: 帧 {i} 内容不符")
    samples = array.array("f")
    samples.frombytes(subprocess.check_output(cmd + [
        "-map", "0:a:0", "-af", "aresample=async=1:first_pts=0",
        "-ac", "1", "-ar", str(RATE), "-f", "f32le", "pipe:1"]))
    if sys.byteorder != "little":
        samples.byteswap()
    # 延迟片保留 AAC 编码前导 1024 样本，剪辑表空段以毫秒取整为 178 ms。
    expected = [tick*480 + (8544+1024 if delayed else 0) for tick in PULSES]
    peaks = []
    for i, value in enumerate(samples):
        if abs(value) > 0.05 and (not peaks or i-peaks[-1] > 480):
            peaks.append(i)
    if len(peaks) != len(expected) or any(abs(a-b) >= 30 for a, b in zip(peaks, expected)):
        raise ValueError(f"{path}: 脉冲不符 {peaks}")
    print(f"reference file={path.name} frames={len(rows)} b_frames={bool(b_frames)} "
          f"duration=2.490 tail_ms=10 markers=match pcm48000={peaks}")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--generate", type=Path, help="在新目录生成并验证，默认只检查随附样片")
    folder = parser.parse_args().generate
    if folder:
        folder.mkdir(parents=True)
    for file, b_count, lag in [("examples/timing.mp4", 3, 0),
                                ("scripts/compat/timing-plain.mp4", 0, 0),
                                ("scripts/compat/timing-lag.mp4", 3, 0.2)]:
        source = make(folder, Path(file).stem, b_count, lag) if folder else ROOT / file
        verify(source, b_count, lag)

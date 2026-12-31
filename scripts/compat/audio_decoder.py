"""Windows 显式计量。生成三次独立脉冲与 VP9 视频色卡，检查 FFmpeg 子进程。
不读用户文件，不打开声卡。所有媒体和解码副本都放在本轮临时目录。
"""
import os
from pathlib import Path
import subprocess
from tempfile import TemporaryDirectory


ROOT = Path(__file__).resolve().parents[2]


def compare_edge(path):
    """分开对照媒体元素时长和实际解码帧数，Opus 的预跳样本使两者并不相等。"""
    import base64
    from playwright.sync_api import sync_playwright

    with sync_playwright() as pw:
        browser = pw.chromium.launch(channel="msedge", headless=True,
            args=["--disable-gpu", "--disable-background-networking"])
        page = browser.new_page()
        result = page.evaluate("""async data => {
            const bytes = Uint8Array.from(atob(data), c => c.charCodeAt(0))
            const audio = new Audio()
            const url = URL.createObjectURL(new Blob([bytes], {type:"audio/ogg; codecs=opus"}))
            await new Promise((ok, error) => {
                audio.onloadedmetadata = ok
                audio.onerror = () => error(Error("Opus metadata"))
                audio.src = url
            })
            const ctx = new OfflineAudioContext(2, 48000, 48000)
            const pcm = await ctx.decodeAudioData(bytes.buffer)
            URL.revokeObjectURL(url)
            return [audio.duration, pcm.duration, pcm.sampleRate, pcm.length]
        }""", base64.b64encode(path.read_bytes()).decode())
        browser.close()
    if result != [3.2565, 3.25, 48000, 156000]:
        raise RuntimeError(f"浏览器参考值变化 {result}")
    print("edge media_duration=3.2565 pcm_duration=3.25 rate=48000 frames=156000")


def run(folder, edge):
    opus = folder / "impulses.opus"
    video = folder / "poster.webm"
    env = {**os.environ, "TEMP": str(folder), "TMP": str(folder),
           "BETTER_CUI_INTERNAL_ONLY": "0", "BETTER_CUI_TEST_OPUS": str(opus),
           "BETTER_CUI_TEST_VP9": str(video)}
    ffmpeg = Path(env.get("BETTER_CUI_FFMPEG_DIR", "")) / "ffmpeg.exe"

    def make(expression, *options):
        # 合成器不经过媒体预览路径。计量只统计下方 Rust 测试实际使用的解码器。
        subprocess.run([ffmpeg, "-nostdin", "-v", "error", "-n", "-f", "lavfi",
                        "-i", expression, *options], env=env, cwd=ROOT, check=True,
                       creationflags=subprocess.CREATE_NO_WINDOW)

    make(r"aevalsrc=0.6*eq(n\,12000)+0.8*eq(n\,84000)+0.9*eq(n\,155000):s=48000:d=3.25",
         "-c:a", "libopus", "-b:a", "128k", opus)
    make("testsrc2=s=640x360:r=24:d=1", "-c:v", "libvpx-vp9", "-threads", "2", "-speed", "6", video)
    if edge:
        compare_edge(opus)
    result = subprocess.run(["cargo", "test", "--locked", "--offline", "--release",
        "--features", "metrics", "--", "--include-ignored", "--nocapture", "--test-threads=1",
        "waveform_short_reads_and_incomplete_tail", "external_audio_waveform_and_playback",
        "external_poster_matches_and_releases_files"], cwd=ROOT, env=env,
        stdout=subprocess.PIPE, encoding="utf8")
    print(result.stdout, flush=True)
    result.check_returncode()
    if "3 passed; 0 failed" not in result.stdout:
        raise RuntimeError("音频与视频计量测试没有全部运行")


if __name__ == "__main__":
    import argparse
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--edge", action="store_true", help="同时核对浏览器元数据和解码时长")
    if os.name != "nt":
        raise SystemExit("需要 Windows WDDM")
    with TemporaryDirectory(prefix="better-cui-decode-") as tmp:
        run(Path(tmp), parser.parse_args().edge)

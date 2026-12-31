"""用 Edge 的 HTMLVideoElement 核对同一批编号样片的显示时刻，仅读取视频像素。"""
import argparse
import base64
import os
import json
import subprocess
from pathlib import Path
from tempfile import TemporaryDirectory

from playwright.sync_api import sync_playwright

from film import ROOT, mux
from vfr import PTS


# 视频只在空白页中使用内联数据，既不请求后端，也不依赖用户的浏览器配置。
# seeked 后读取方格的红色通道，避免用浏览器报告的 currentTime 自证画面正确。
READ = r"""
async ({source, starts}) => {
    const v = document.createElement("video")
    v.muted = true
    const canvas = document.createElement("canvas")
    canvas.width = 320
    canvas.height = 176
    const context = canvas.getContext("2d", {willReadFrequently: true})
    const waitFor = (event, action) => new Promise((resolve, reject) => {
        const deadline = setTimeout(() => reject(new Error(event + " timeout")), 5000)
        v.onerror = () => reject(new Error("video error " + v.error.code))
        v.addEventListener(event, () => {
            clearTimeout(deadline)
            resolve()
        }, {once: true})
        action()
    })
    await waitFor("loadeddata", () => v.src = source)
    const actual = []
    for (let i = 0; i < starts.length; i++) {
        const end = starts[i + 1] ?? v.duration
        // 每个保持区间内选一个点，避免不同容器在舍入边界的歧义。
        const at = (starts[i] + end) / 2
        await waitFor("seeked", () => v.currentTime = at)
        context.drawImage(v, 0, 0)
        let number = 0
        for (let bit = 0; bit < 5; bit++) {
            if (context.getImageData(46 + 44 * bit, 36, 1, 1).data[0] > 140) number |= 1 << bit
        }
        actual.push(number)
    }
    return actual
}
"""


def with_display_durations(path):
    """保留原轨和所有 PTS，另制按相邻 PTS 计算帧长的对照。按时间而非包序号映射 B 帧。"""
    duration = "30"
    for start, end in reversed(list(zip(PTS, PTS[1:]))):
        duration = f"if(eq(PTS,{start * 10}),{(end - start) * 10},{duration})"
    control = path.with_stem("control")
    subprocess.run(["ffmpeg", "-nostdin", "-v", "error", "-i", path, "-c", "copy",
                    "-bsf:v", "setts=pts=PTS:dts=DTS:duration='" + duration + "'", control], check=True)

    def entries(video):
        args = ["ffprobe", "-v", "error", "-show_entries", "packet=pts,duration,data_hash",
                "-show_data_hash", "sha256", "-of", "json", video]
        return sorted((p["pts"], p["data_hash"], p.get("duration"))
                      for p in json.loads(subprocess.check_output(args))["packets"])

    before, after = entries(path), entries(control)
    assert [row[:2] for row in before] == [row[:2] for row in after]
    assert [row[0] for row in after] == [t * 10 for t in PTS]
    durations = [(b - a) * 10 for a, b in zip(PTS, PTS[1:])] + [30]
    assert [row[2] for row in after] == durations
    print(path.suffix, "packet_payloads_and_pts=match", "durations_ms=", durations)
    return control.read_bytes()


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--rust", action="store_true", help="同时运行 Rust 播放器的编号样片回归")
    args = parser.parse_args()
    with TemporaryDirectory() as tmp, sync_playwright() as pw:
        browser = pw.chromium.launch(channel="msedge", headless=True,
                                     args=["--disable-gpu", "--disable-accelerated-video-decode"])
        try:
            print("Edge", browser.version)
            for ext, mime in [("webm", "video/webm"), ("mkv", "video/x-matroska")]:
                path = Path(tmp) / f"timing.{ext}"
                for mode, raw in [("original", mux(path)), ("durations", with_display_durations(path))]:
                    source = f"data:{mime};base64," + base64.b64encode(raw).decode("ascii")
                    page = browser.new_page()
                    actual = page.evaluate(READ, {"source": source, "starts": [t / 100 for t in PTS]})
                    page.close()
                    mismatch = [(i, n) for i, n in enumerate(actual) if i != n]
                    print(f"{ext} {mode} midpoint_seeks={len(actual)} mismatch={mismatch}", flush=True)
                    # 原样片的包时长有重叠，保留实测差异，不把某一版浏览器的取舍当成规范。
                    if mode == "durations":
                        assert not mismatch, (ext, mismatch)
        finally:
            browser.close()

        if args.rust:
            # 同一轮产生的四个文件使用完即清理。只在子进程中允许软件解码。
            for stem in ("timing", "control"):
                env = os.environ.copy()
                env.pop("BETTER_CUI_INTERNAL_ONLY", None)
                for ext in ("webm", "mkv"):
                    env[f"BETTER_CUI_TIMING_{ext.upper()}"] = str(Path(tmp) / f"{stem}.{ext}")
                print("Rust", stem, flush=True)
                subprocess.run(["cargo", "test", "--release", "--locked", "--features", "metrics",
                                "--", "--ignored", "--nocapture", "--test-threads=1",
                                "external_vfr_numbered_frames"], check=True, cwd=ROOT, env=env)


if __name__ == "__main__":
    main()

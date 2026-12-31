"""给项目自带的合成计时短片添加 FFmpeg 工作流标签，测试不需要模型或私人素材。"""
import json
from pathlib import Path
import subprocess
import sys

ROOT = Path(__file__).resolve().parents[2]


def mux(path, api=None, workflow=None):
    """仅使用合成视频轨。prompt 先写，保证不能靠第一个 JSON 决定优先级。"""
    args = ["ffmpeg", "-nostdin", "-v", "error", "-y", "-i", ROOT / "examples/timing.mp4",
            "-map", "0:v:0", "-an", "-map_metadata", "-1"]
    # WebM 需要 VP9，MKV 和 MP4 可直接拷贝样例的 H.264 轨。
    if path.suffix == ".webm":
        args.extend(["-c:v", "libvpx-vp9", "-deadline", "realtime", "-cpu-used", "8", "-threads", "2"])
    else:
        args.extend(["-c:v", "copy"])
        if path.suffix == ".mp4":
            args.extend(["-movflags", "use_metadata_tags"])
    for key, doc in (("prompt", api), ("workflow", workflow)):
        if doc is not None:
            text = doc if isinstance(doc, str) else json.dumps(doc, ensure_ascii=False, separators=(",", ":"))
            args.extend(["-metadata", f"{key}={text}"])
    subprocess.run([*args, path], check=True)
    return path.read_bytes()


if __name__ == "__main__":
    api = json.loads((ROOT / "examples/api/gradient.json").read_bytes())
    graph = json.loads((ROOT / "examples/gradient.json").read_bytes())
    (ROOT / "target").mkdir(exist_ok=True)
    for mode, prompt, canvas in [("api", api, None), ("both", api, graph),
                                 ("plain", None, None), ("invalid", api, "{")]:
        if "--ebml" in sys.argv:
            for ext in ("webm", "mkv"):
                mux(ROOT / f"target/ebmlqa-{mode}.{ext}", prompt, canvas)
        else:
            mux(ROOT / f"target/filmqa-{mode}.mp4", prompt, canvas)

"""使用原版 SaveWEBM 与 SaveVideo 完成实际输出往返。仅在临时 CPU 服务运行合成色块。"""
from pathlib import Path
import json
import socket
import subprocess
import sys
import tempfile
import time
from urllib.request import urlopen

ROOT = Path(__file__).resolve().parents[2]
EXE = ROOT / "target/release/Better-CUI.exe"
PORT = 18193
BASE = f"http://127.0.0.1:{PORT}"


def request(path, body=None):
    data = None if body is None else json.dumps(body).encode()
    with urlopen(BASE + path, data, timeout=15) as response:
        return json.load(response)


def graph(ext, prefix):
    # 固定输入和输出前缀。浏览器文件、用户目录和后端返回的节点表都不会进入提交内容。
    nodes = {"1": {"class_type": "EmptyImage", "inputs": {
        "width": 128, "height": 96, "color": 0x27B2AA, "batch_size": 4}}}
    if ext == "webm":
        nodes["2"] = {"class_type": "SaveWEBM", "inputs": {
            "images": ["1", 0], "filename_prefix": prefix, "codec": "vp9", "fps": 8.0, "crf": 22.0}}
    else:
        nodes["2"] = {"class_type": "CreateVideo", "inputs": {
            "images": ["1", 0], "fps": 8.0, "bit_depth": "auto", "color_space": "sRGB",
            "chroma_subsampling": "auto", "codec": "none"}}
        nodes["3"] = {"class_type": "SaveVideo", "inputs": {
            "video": ["2", 0], "filename_prefix": prefix, "format": "mkv",
            "format.codec": "h264", "format.codec.encoding": "auto", "codec": "auto"}}
    return nodes


def run_case(tmp, catalog, ext, layout):
    prefix = ext + ("_both" if layout else "_api")
    api = graph(ext, prefix)
    source = tmp / (prefix + ".json")
    source.write_text(json.dumps(api), "utf8")

    def rust(path, flag, suffix):
        dst = tmp / (prefix + suffix)
        subprocess.run([EXE, path, "--catalog", catalog, flag, dst],
                       stdout=subprocess.DEVNULL, check=True)
        return dst

    payload = {"prompt": api}
    if layout:
        canvas = rust(source, "--import-api", ".canvas.json")
        doc = json.loads(canvas.read_bytes())
        # 画布独有的位置和中文标题用来区分真实恢复与根据 prompt 重新排版。
        doc["nodes"][0].update({"pos": [-880, 260], "title": "嵌入画布 · 色块"})
        canvas.write_text(json.dumps(doc, ensure_ascii=False), "utf8")
        payload["extra_data"] = {"extra_pnginfo": {"workflow": doc}}
    pid = request("/prompt", payload)["prompt_id"]
    deadline = time.monotonic() + 60
    while time.monotonic() < deadline:
        result = request("/history/" + pid).get(pid)
        if result:
            assert result["status"]["status_str"] == "success", result["status"]
            break
        time.sleep(.2)
    else:
        raise RuntimeError("合成视频未完成")
    video, = (tmp / "output").glob(prefix + "_*." + ext)
    raw = video.read_bytes()
    probe = json.loads(subprocess.check_output([
        "ffprobe", "-v", "error", "-select_streams", "v:0", "-count_frames",
        "-show_entries", "stream=nb_read_frames,codec_name:format_tags=prompt,workflow",
        "-of", "json", video]))
    stream = probe["streams"][0]
    assert stream["nb_read_frames"] == "4"
    tags = {k.lower(): json.loads(v) for k, v in probe["format"]["tags"].items()}
    assert tags["prompt"] == api
    if layout:
        assert tags["workflow"] == doc
        before = rust(canvas, "--render", ".expected.png")
        # 保持窗口文件名完全相同，排除工具栏及字形图集顺序的干扰。
        # 副本使用 JSON 后缀，内容是原封不动的视频；读取器必须按文件头识别。
        # 后续执行图导出始终使用原视频路径，另行覆盖真实后缀。
        same_name = tmp / "video" / canvas.name
        same_name.parent.mkdir(exist_ok=True)
        same_name.write_bytes(raw)
        after = rust(same_name, "--render", ".actual.png")
        assert before.read_bytes() == after.read_bytes()
    else:
        assert "workflow" not in tags
    recovered = json.loads(rust(video, "--export-api", ".api.json").read_bytes())
    assert set(recovered) == set(api)
    for key, node in api.items():
        for field in ("class_type", "inputs"):
            assert recovered[key][field] == node[field], (key, field, recovered[key][field], node[field])
    assert video.read_bytes() == raw
    print(f"embedded_output type={ext} codec={stream['codec_name']} frames=4 layout={layout} "
          f"render={'match' if layout else 'reconstructed'} inputs=match source=unchanged", flush=True)


def main():
    with tempfile.TemporaryDirectory(prefix="ebml-fixture-", dir=ROOT / "target") as directory:
        tmp = Path(directory)
        # 首先确认端口空闲，服务启动后只向持有本次独立输出目录的副本提交。
        with socket.socket() as sock:
            sock.bind(("127.0.0.1", PORT))
        for folder in ("user", "input", "output"):
            (tmp / folder).mkdir()
        args = [sys.executable, "-B", "-s", "target/comfy-test/main.py", "--cpu", "--listen",
                "127.0.0.1", "--port", str(PORT), "--disable-all-custom-nodes", "--disable-auto-launch",
                "--user-directory", tmp / "user", "--temp-directory", tmp / "temp",
                "--output-directory", tmp / "output", "--input-directory", tmp / "input",
                "--database-url", "sqlite:///:memory:"]
        proc = subprocess.Popen(args, cwd=ROOT, creationflags=getattr(subprocess, "CREATE_NO_WINDOW", 0))
        try:
            deadline = time.monotonic() + 100
            while time.monotonic() < deadline and proc.poll() is None:
                try:
                    if str(tmp / "output") in request("/system_stats")["system"]["argv"]:
                        break
                except OSError:
                    pass
                time.sleep(.3)
            else:
                raise RuntimeError("临时 CPU 服务未启动或目录不符")
            catalog = tmp / "catalog.json"
            catalog.write_text(json.dumps(request("/object_info")), "utf8")
            for ext in ("webm", "mkv"):
                for layout in (False, True):
                    run_case(tmp, catalog, ext, layout)
        finally:
            if proc.poll() is None:
                proc.terminate()
            proc.wait(timeout=15)


if __name__ == "__main__":
    main()

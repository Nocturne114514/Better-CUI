"""只向项目隔离后端执行无模型视频示例。比较两种编译结果、重开参数和解码后的每帧。"""
import copy
import hashlib
import io
import json
from pathlib import Path
import subprocess
import tempfile
import time
import urllib.parse
import urllib.request

import av
from compare import BASE, ROOT, EXE, compare, compile_graph, sync_playwright


def request(path, body=None):
    data = None if body is None else json.dumps(body).encode()
    req = urllib.request.Request(BASE + path, data=data, headers={"Content-Type": "application/json"})
    with urllib.request.urlopen(req, timeout=30) as response:
        return json.load(response)


def execute(api):
    # 只允许内置的封闭节点集合。三个输出都由 VideoTrim / VideoCrop 写入临时目录。
    assert len(api) == 15 and {n["class_type"] for n in api.values()} <= {
        "EmptyImage", "SolidMask", "FeatherMask", "ImageCompositeMasked", "ImageBatch",
        "ImageFlip", "ImageInvert", "CreateVideo", "VideoTrim", "VideoCrop"}
    tid = request("/prompt", {"prompt": api})["prompt_id"]
    for _ in range(150):
        entry = request("/history/" + tid).get(tid)
        if entry:
            break
        time.sleep(0.2)
    assert entry and entry["status"]["status_str"] == "success"
    outputs = entry["outputs"]
    assert set(outputs) == {"13", "14", "15"}
    result = {}
    for key, out in outputs.items():
        desc = out["images"][0]
        assert desc["type"] == "temp"
        q = urllib.parse.urlencode({k: desc[k] for k in ("filename", "type", "subfolder")})
        with urllib.request.urlopen(BASE + "/view?" + q, timeout=30) as response:
            encoded = response.read()
        with av.open(io.BytesIO(encoded)) as video:
            frames = [(f.width, f.height, f.time, hashlib.sha256(f.to_ndarray(format="rgb24").tobytes()).digest())
                      for f in video.decode(video=0)]
            result[key] = frames
    return result


def main():
    assert request("/object_info/TextToList")["TextToList"]["python_module"] == "custom_nodes.better_cui_fixture"
    doc = json.loads((ROOT / "examples/video-edit.json").read_text("utf8"))
    with tempfile.TemporaryDirectory(dir=ROOT / "target") as tmp, sync_playwright() as pw:
        directory = Path(tmp)
        browser = pw.chromium.launch(channel="msedge", headless=True,
                                     args=["--disable-gpu", "--disable-background-networking"])
        page = browser.new_page()
        page.route("**/*", lambda r: r.continue_() if r.request.url.startswith(BASE + "/")
                   and "/prompt" not in r.request.url else r.abort())
        page.goto(BASE + "/", wait_until="domcontentloaded")
        page.wait_for_function("()=>!!window.app?.canvas && !!LiteGraph?.registered_node_types?.VideoTrim")
        # 独立创建两个原版节点，避免只对照现成 JSON 的默认值。
        defaults = page.evaluate("""async()=>{
            const g=app.graph
            g.clear()
            for (const t of ['VideoTrim','VideoCrop']) g.add(LiteGraph.createNode(t))
            return (await app.graphToPrompt()).workflow.nodes.map(n=>[n.inputs.map(p=>p.name),n.widgets_values])
        }""")
        assert defaults == [[["video"], [{"trim": {"start_time": 0, "duration": 0}}, False]],
                            [["video"], [{"crop": dict(x=0, y=0, width=0, height=0)}]]]
        for tag, xy, start, dimensions in [
                ("demo", (96, 64, 384, 256), 0.5, (384, 256)),
                ("edited", (160, 96, 448, 288), 0, (448, 288)),
                ("odd", (97, 67, 981, 65), 0, (672, 64))]:
            candidate = copy.deepcopy(doc)
            for n, field, val in [
                (candidate["nodes"][13], "trim", {"start_time": start, "duration": 1}),
                (candidate["nodes"][14], "crop", dict(zip(["x", "y", "width", "height"], xy)))]:
                n["widgets_values_named"][field] = n["widgets_values"][0] = {field: val}
            api = compare(page, directory, tag, candidate)
            ours = compile_graph(candidate, directory, tag)
            assert api == ours
            restored = directory / f"{tag}-restored.json"
            subprocess.run([EXE, directory / f"{tag}.api.json", "--import-api", restored, "--server", BASE],
                           cwd=ROOT, check=True, stdout=subprocess.DEVNULL)
            assert compare(page, directory, tag + "-import", json.loads(restored.read_text("utf8"))) == api
            a, b = execute(api), execute(ours)
            assert a == b
            for node, shape, times in [("13", (768, 512), [0, 0.5, 1, 1.5]),
                                       ("14", (768, 512), [0, 0.5]), ("15", dimensions, [0, 0.5])]:
                assert [f[:2] for f in a[node]] == [shape] * len(times)
                assert [f[2] for f in a[node]] == times
                assert len(set(f[3] for f in a[node])) == len(times)
            print(f"video_browser case={tag} api=match resave=match import=match frames=4+2+2 pixels=match crop={dimensions}")
        browser.close()


if __name__ == "__main__":
    main()

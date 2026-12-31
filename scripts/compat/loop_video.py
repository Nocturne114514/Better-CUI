"""只在隔离后端比较 Loop 参考前端的控件、序列化、音视频裁剪及首尾插帧。"""
import json
import tempfile
import time
from io import BytesIO
from pathlib import Path
from urllib.parse import urlencode
from urllib.request import urlopen

from PIL import Image
from playwright.sync_api import sync_playwright
from compare import BASE, ROOT, compare


def execute(api):
    allowed = {"MiniMaxH3Loop", "MiniMaxH3LoopDecode", "MiniMaxH3LoopControlVideo",
               "LoopInterpolate", "ImageFromBatch", "EmptyImage", "ImageBatch",
               "BCUI_LoopRefs", "BCUI_LoopTrace", "MiniMaxH3ReferenceToVideo",
               "BCUI_UnitModel", "BCUI_LoopProbe", "PreviewAudio", "PreviewImage",
               "PreviewAny", "ShowText|pysssss"}
    for node in api.values():
        if node["class_type"] not in allowed or (node["class_type"] == "LoopInterpolate"
                and node["inputs"]["method"] != "RIFE 4.9"):
            raise ValueError("隔离测试仅支持固定节点和本地 4.9 权重")
    with urlopen(BASE + "/prompt", data=json.dumps({"prompt": api}).encode(), timeout=15) as r:
        key = json.load(r)["prompt_id"]
    for _ in range(200):
        with urlopen(BASE + "/history/" + key, timeout=10) as r:
            task = json.load(r).get(key)
        if task:
            if task["status"]["status_str"] != "success":
                raise RuntimeError("隔离后端未能完成合成测试")
            return task["outputs"]
        time.sleep(0.15)
    raise TimeoutError("missing result")


def read_media(info):
    with urlopen(BASE + "/view?" + urlencode(info), timeout=15) as r:
        return r.read()


def pixels(info):
    return Image.open(BytesIO(read_media(info))).convert("RGB").tobytes()


def main():
    with urlopen(BASE + "/object_info", timeout=20) as r:
        m = json.load(r)
    fresh = json.loads((ROOT / "target/mt-defaults.json").read_text("utf8"))
    assert len(fresh) == 5
    for name in [*fresh, "BCUI_LoopProbe", "BCUI_LoopRefs", "BCUI_LoopTrace"]:
        if name != "MiniMaxH3ReferenceToVideo":
            assert m[name]["python_module"] == "custom_nodes.better_loop_fixture"
    assert m["RIFE VFI"]["python_module"] == "custom_nodes.better_rife_fixture"
    with sync_playwright() as pw, tempfile.TemporaryDirectory(dir=ROOT / "target") as td:
        browser = pw.chromium.launch(channel="msedge", headless=True,
                                     args=["--disable-gpu", "--disable-background-networking"])
        page = browser.new_page()
        page.route("**/*", lambda r: r.continue_() if r.request.url.startswith(BASE + "/") else r.abort())
        page.goto(BASE + "/", wait_until="domcontentloaded")
        page.wait_for_function("""() => Boolean(window.app?.graph && app?.graphToPrompt
            && window.LiteGraph?.registered_node_types?.MiniMaxH3Loop)""")
        for name, expected in fresh.items():
            actual = page.evaluate("""t => {
                const n = LiteGraph.createNode(t)
                return [n.inputs.map(p => p.name), (n.widgets??[]).map(w => [w.name, w.value])]
            }""", name)
            assert actual == expected, name
        print("loop_defaults=5 match")
        folder = Path(td)
        with urlopen(BASE + "/free", data=b'{"free_memory":true}', timeout=10):
            pass
        time.sleep(1)
        for link, expected in ((0, "image,video,audio,video,audio"),
                               (3, "image,audio,video,audio"), (4, "image,video,audio")):
            doc = json.loads((ROOT / f"target/mt-ref-{link}.json").read_text("utf8"))
            api = compare(page, folder, f"refs-{link}", doc)
            assert execute(api)["4"]["text"] == [expected]
            print(f"disconnected={link} order={expected} match")
        for views in (1, 2):
            doc = json.loads((ROOT / "scripts/compat/loop-probe.json").read_text("utf8"))
            n = doc["nodes"][1]
            if views == 2:
                n["widgets_values"] = [1, 2, False]
                n["widgets_values_named"].update(views=2, rotate=False)
            api = compare(page, folder, f"probe-{views}", doc)
            assert api["2"]["inputs"]["rotate"] == (views == 1)
            result = execute(api)
            images = result["5"]["images"]
            rgb = b"".join(map(pixels, images))
            assert len(images) == 34 and rgb == (ROOT / f"target/mt-probe-{views}.rgb").read_bytes()
            # FLAC 的 STREAMINFO 头给出采样率和精确样本数，避免用容器的浮点时长猜测。
            raw = read_media(result["6"]["audio"][0])
            assert raw.startswith(b"fLaC") and raw[4] & 127 == 0
            data = int.from_bytes(raw[18:26], 'big')
            rate, count = data >> 44, data & ((1 << 36) - 1)
            assert (rate, count) == (8000, 11400), (rate, count)
            print(f"views={views} frames=34 pixels={len(rgb)//3} changed=0 audio={count}@{rate}")
        for factor in (2, 3):
            doc = json.loads((ROOT / "examples/loop-video.json").read_text("utf8"))
            n = doc["nodes"][3]
            n["widgets_values"][1] = n["widgets_values_named"]["multiplier"] = factor
            api = compare(page, folder, f"cycle-{factor}", doc)
            outputs = execute(api)
            assert float(outputs["9"]["text"][0]) == factor * 24
            images = outputs["5"]["images"]
            rgb = b"".join(map(pixels, images))
            assert len(images) == factor * 2 and rgb == (ROOT / f"target/mt-cycle-{factor}.rgb").read_bytes()
            assert pixels(outputs["8"]["images"][0]) == pixels(images[0])
            print(f"factor={factor} frames={len(images)} pixels={len(rgb)//3} changed=0 start=match")
        browser.close()


if __name__ == "__main__":
    main()

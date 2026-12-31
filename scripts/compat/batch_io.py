"""用相同的合成画布核对上游浏览器与 Rust，所有浏览器请求限定于隔离服务。"""
import json
import tempfile
import time
from urllib.parse import urlencode
from urllib.request import urlopen
from io import BytesIO
from PIL import Image
from pathlib import Path
from playwright.sync_api import sync_playwright
from compare import BASE, ROOT, compare


def execute(prompt):
    # 不执行文本写入图；只允许已安装的隔离节点和固定的输入目录。
    allowed = {"EmptyFlux2LatentImage", "EmptyLatentImage", "BCUI_LatentProbe",
               "SesquiLatentUpscale", "ColorMatchV2", "Load Image Batch", "PreviewImage"}
    if any(node["class_type"] not in allowed for node in prompt.values()):
        raise ValueError("unexpected graph")
    for node in prompt.values():
        if node["class_type"] == "Load Image Batch" and node["inputs"]["path"] != "target/batch-in":
            raise ValueError("unexpected input")
    with urlopen(BASE + "/prompt", data=json.dumps({"prompt": prompt}).encode(), timeout=15) as r:
        key = json.load(r)["prompt_id"]
    deadline = time.monotonic() + 60
    while time.monotonic() < deadline:
        with urlopen(BASE + "/history/" + key, timeout=10) as r:
            task = json.load(r).get(key)
        if task:
            return task["outputs"]
        time.sleep(0.15)
    raise TimeoutError("missing result")


def main():
    with urlopen(BASE + "/object_info", timeout=20) as r:
        catalog = json.load(r)
    for name in ("BCUI_LatentProbe", "SesquiLatentUpscale", "ColorMatchV2", "Load Image Batch"):
        if catalog[name]["python_module"] != "custom_nodes.better_batch_fixture":
            raise ValueError("wrong test backend")
    with sync_playwright() as pw, tempfile.TemporaryDirectory(dir=ROOT / "target") as td:
        browser = pw.chromium.launch(channel="msedge", headless=True,
                                     args=["--disable-gpu", "--disable-background-networking"])
        page = browser.new_page()
        page.route("**/*", lambda r: r.continue_() if r.request.url.startswith(BASE + "/") else r.abort())
        page.goto(BASE + "/", wait_until="domcontentloaded")
        page.wait_for_function("""() => Boolean(window.app?.graph && app?.graphToPrompt
            && window.LiteGraph?.registered_node_types?.SesquiLatentUpscale)""")
        # 只清理独立服务的执行缓存，保证与 Rust 上一轮预测没有结果复用。
        # 每种方法和格式的执行图参数都不同。
        with urlopen(BASE + "/free", data=b'{"free_memory":true}', timeout=10):
            pass
        time.sleep(1)
        folder = Path(td)
        doc = json.loads((ROOT / "examples/batch-text.json").read_text("utf8"))
        for mode in ("single_image", "incremental_image", "random"):
            n = doc["nodes"][1]
            n["widgets_values"][0] = n["widgets_values_named"]["mode"] = mode
            api = compare(page, folder, "batch-" + mode, doc)
            assert api["2"]["inputs"]["path"] == ["1", 0]
            assert api["2"]["inputs"]["mode"] == mode and "control_after_generate" not in api["2"]["inputs"]
            assert api["6"]["inputs"]["filename_prefix"] == ["2", 1]
            assert api["6"]["inputs"]["path"] == ["5", 0]
        doc = json.loads((ROOT / "examples/color-match.json").read_text("utf8"))
        for method in ("mkl", "hm", "reinhard_lab_gpu"):
            n = doc["nodes"][2]
            n["widgets_values"][0] = n["widgets_values_named"]["method"] = method
            api = compare(page, folder, "color-" + method, doc)
            assert api["3"]["inputs"]["method"] == method
            info = execute(api)["6"]["images"][0]
            with urlopen(BASE + "/view?" + urlencode(info), timeout=15) as r:
                rgb = Image.open(BytesIO(r.read())).convert("RGB").tobytes()
            assert len(rgb) == 128 * 96 * 3 and rgb == (ROOT / f"target/bt-{method}.rgb").read_bytes()
            print(f"pixels-{method} rgb_pixels=12288 changed=0")
        doc = json.loads((ROOT / "examples/sesqui-test.json").read_text("utf8"))
        for fmt, kind in (("SDXL", "EmptyLatentImage"), ("Flux2", "EmptyFlux2LatentImage")):
            n = doc["nodes"][1]
            n["widgets_values"][0] = n["widgets_values_named"]["model_format"] = fmt
            doc["nodes"][0]["type"] = kind
            api = compare(page, folder, "latent-" + fmt, doc)
            assert api["2"]["inputs"]["model_format"] == fmt
            actual = execute(api)["3"]["text"][0]
            assert actual == (ROOT / f"target/bt-{fmt}.txt").read_text("utf8")
            print(f"tensor-{fmt} shape_and_hash=match")
        browser.close()


if __name__ == "__main__":
    main()

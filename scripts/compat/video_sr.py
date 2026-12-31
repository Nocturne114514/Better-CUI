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
    # 只提交固定的三类内置节点和已限定为本地权重的 RIFE，放大图只对照执行参数。
    assert all(n["class_type"] in {"EmptyImage", "ImageBatch", "RIFE VFI", "PreviewImage"}
               for n in prompt.values())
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
    assert catalog["RIFE VFI"]["python_module"] == "custom_nodes.better_rife_fixture"
    for name in ("ReCaVSRLoader", "ReCaVSRUpscale"):
        assert catalog[name]["python_module"] == "custom_nodes.better_reca_fixture"
    with sync_playwright() as pw, tempfile.TemporaryDirectory(dir=ROOT / "target") as td:
        browser = pw.chromium.launch(channel="msedge", headless=True,
                                     args=["--disable-gpu", "--disable-background-networking"])
        page = browser.new_page()
        page.route("**/*", lambda r: r.continue_() if r.request.url.startswith(BASE + "/") else r.abort())
        page.goto(BASE + "/", wait_until="domcontentloaded")
        page.wait_for_function("""() => Boolean(window.app?.graph && app?.graphToPrompt
            && window.LiteGraph?.registered_node_types?.ReCaVSRUpscale)""")
        # 创建节点与加载保存的文档走不同的前端逻辑，分别核对普通端口和全部控件。
        fresh = json.loads((ROOT / "target/rv-defaults.json").read_text("utf8"))
        for name in ("ReCaVSRLoader", "ReCaVSRUpscale", "RIFE VFI"):
            actual = page.evaluate("""t => {
                const n = LiteGraph.createNode(t)
                return [n.inputs.map(p => p.name), n.widgets.map(w => [w.name, w.value])]
            }""", name)
            assert actual == fresh[name], name
            print(f"{name} inputs={len(actual[0])} widgets={len(actual[1])} defaults=match")
        folder = Path(td)
        doc = json.loads((ROOT / "examples/recavsr.json").read_text("utf8"))
        for mode in ("video", "images"):
            if mode == "images":
                # 保持同一个连线编号，两个方向和插槽类型都要更新。
                doc["nodes"][3]["outputs"][0]["links"].remove(3)
                doc["nodes"][0]["outputs"][0]["links"].append(3)
                doc["nodes"][2]["inputs"][1]["link"] = None
                doc["nodes"][2]["inputs"][2]["link"] = 3
                doc["links"][2] = [3, 1, 0, 3, 2, "IMAGE"]
            api = compare(page, folder, "recavsr-" + mode, doc)
            inputs = api["3"]["inputs"]
            assert inputs["fps"] == ["5", 2] and inputs[mode] == (["4", 0] if mode == "video" else ["1", 0])
            assert inputs["kv_offload"] and inputs["seed"] == 42 and "control_after_generate" not in inputs
        doc = json.loads((ROOT / "examples/rife.json").read_text("utf8"))
        with urlopen(BASE + "/free", data=b'{"free_memory":true}', timeout=10):
            pass
        time.sleep(1)
        for factor in (2, 4):
            n = doc["nodes"][3]
            n["widgets_values"][2] = n["widgets_values_named"]["multiplier"] = factor
            api = compare(page, folder, "rife-" + str(factor), doc)
            assert api["4"]["inputs"]["multiplier"] == factor
            images = execute(api)["5"]["images"]
            assert len(images) == factor + 1
            rgb = bytearray()
            for info in images:
                with urlopen(BASE + "/view?" + urlencode(info), timeout=15) as r:
                    img = Image.open(BytesIO(r.read())).convert("RGB")
                    assert img.size == (256, 160)
                    rgb.extend(img.tobytes())
            assert rgb == (ROOT / f"target/rv-{factor}.rgb").read_bytes()
            print(f"rife factor={factor} frames={len(images)} pixels={len(rgb)//3} changed=0")
        browser.close()


if __name__ == "__main__":
    main()

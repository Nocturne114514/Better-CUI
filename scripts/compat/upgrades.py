"""回读升级后的执行图并对照图像。只提交仓库内的两色合成图。
文本生成仅检查图结构，绝不提交模型任务，也不把本机工作流传给浏览器。
"""
import json
import os
import subprocess
import tempfile
import time
from io import BytesIO
from pathlib import Path
from urllib.parse import urlencode
from urllib.request import urlopen

from PIL import Image
from playwright.sync_api import sync_playwright

from compare import BASE, ROOT, compare


def render(api):
    allowed = {"EmptyImage", "ImageBatch", "ImageScaleBy", "ResizeImagesByLongerEdge",
               "ImageScaleToMaxDimension", "ResizeImageMaskNode", "BatchImagesNode", "PreviewImage"}
    assert len(api) == 6 and {n["class_type"] for n in api.values()} <= allowed
    with urlopen(BASE + "/prompt", data=json.dumps({"prompt": api}).encode(), timeout=15) as r:
        uid = json.load(r)["prompt_id"]
    deadline = time.monotonic() + 45
    while time.monotonic() < deadline:
        with urlopen(BASE + "/history/" + uid, timeout=10) as r:
            entry = json.load(r).get(uid)
        if not entry:
            time.sleep(.1)
            continue
        assert entry["status"]["status_str"] == "success"
        batch = []
        for info in entry["outputs"]["6"]["images"]:
            with urlopen(BASE + "/view?" + urlencode(info), timeout=10) as r:
                rgb = Image.open(BytesIO(r.read())).convert("RGB")
                assert rgb.size == (128, 96)
                batch.append(rgb.tobytes())
        assert len(batch) == 2 and batch[0] != batch[1]
        return batch
    raise TimeoutError("隔离服务未返回双图")


def verify():
    with sync_playwright() as pw, tempfile.TemporaryDirectory(dir=ROOT / "target") as tmp:
        folder = Path(tmp)
        env = {**os.environ, "BETTER_CUI_UPGRADE_CASES": tmp, "BETTER_CUI_TEST_SERVER": BASE}
        env.pop("BETTER_CUI_TEXT_WORKFLOWS", None)
        subprocess.run(["cargo", "test", "--locked", "--release", "upgrades_local_and_reference",
                        "--", "--nocapture"], cwd=ROOT, env=env, check=True)
        browser = pw.chromium.launch(channel="msedge", headless=True,
                                     args=["--disable-gpu", "--disable-background-networking"])
        page = browser.new_page()
        page.route("**/*", lambda r: r.continue_() if r.request.url.startswith(BASE + "/")
                   and "/prompt" not in r.request.url else r.abort())
        page.goto(BASE + "/", wait_until="domcontentloaded")
        page.wait_for_function("() => !!window.app?.canvas && !!LiteGraph?.registered_node_types?.TextGenerateV2")
        original = json.loads((ROOT / "examples/upgrades.json").read_text("utf8"))
        before = compare(page, folder, "upgrade-original", original)
        graphs = {}
        for key in ["image", "mixed", "text-on", "text-off"]:
            doc = json.loads((folder / f"{key}.json").read_text("utf8"))
            graphs[key] = compare(page, folder, "upgrade-" + key, doc)
        # 原版恢复某些节点后短暂保留通配输出。主动切换输入后再比对
        # MatchType 的具体类型与不相容分支的移除，避免只检查执行图漏掉交互。
        image = json.loads((folder / "image.json").read_text("utf8"))
        wiring = page.evaluate("""async d=>{
            await app.loadGraphData(d,true,true)
            const graph=app.graph, n=graph.getNodeById(3), b=graph.getNodeById(5)
            const mask=LiteGraph.createNode("SolidMask")
            graph.add(mask)
            n.disconnectInput(0)
            mask.connect(0,n,0)
            const detached=[n.inputs[0].type,n.outputs[0].type,b.inputs[0].link==null]
            n.disconnectInput(0)
            graph.getNodeById(2).connect(0,n,0)
            n.connect(0,b,0)
            return [detached,n.outputs[0].type,b.inputs[0].link!=null]
        }""", image)
        assert wiring == [["IMAGE,MASK", "MASK", True], "IMAGE", True], wiring
        print("upgrade_browser_resize mask=match restored=match")
        browser.close()
        assert graphs["text-on"]["3"]["inputs"]["sampling_mode.seed"] == 87321
        assert graphs["text-on"]["3"]["inputs"]["sampling_mode.presence_penalty"] == .75
        assert "sampling_mode.seed" not in graphs["text-off"]["3"]["inputs"]
        # 两批的顺序、分辨率和每个 RGB 字节都必须一致。
        old = render(before)
        new = render(graphs["image"])
        mixed = render(graphs["mixed"])
        assert old == new == mixed
        print("upgrade_selected ids=2,5 unchanged=3 browser=match rgb_changed=0")
        print(f"upgrade_output batch={len(old)} rgb_pixels={sum(map(len, old)) // 3} changed=0")


if __name__ == "__main__":
    verify()

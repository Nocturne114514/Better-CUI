"""仅对合成图做序列化对照。隔离服务仅注册 RTX 声明，不能执行超分。"""
import json
import tempfile
from copy import deepcopy
from pathlib import Path

from compare import BASE, ROOT, compare
from playwright.sync_api import sync_playwright


def main():
    with sync_playwright() as pw, tempfile.TemporaryDirectory(dir=ROOT / "target") as td:
        browser = pw.chromium.launch(channel="msedge", headless=True,
                                     args=["--disable-gpu", "--disable-background-networking"])
        page = browser.new_page()
        page.route("**/*", lambda r: r.continue_() if r.request.url.startswith(BASE + "/") else r.abort())
        page.goto(BASE + "/", wait_until="domcontentloaded")
        page.wait_for_function("""() => Boolean(window.app?.graph && window.app?.graphToPrompt
            && window.LiteGraph?.registered_node_types?.BetterTestRTXNew)""")
        source = json.loads((ROOT / "examples/controls.json").read_text("utf8"))
        for name in ["RTXVideoSuperResolution", "BetterTestRTXNew"]:
            for dimensions in [False, True]:
                doc = deepcopy(source)
                node = doc["nodes"][1]
                node["type"] = node["properties"]["Node name for S&R"] = name
                if dimensions:
                    node["widgets_values"] = ["target dimensions", 768, 512, "HIGH"]
                    node["widgets_values_named"] = dict(zip(
                        ["resize_type", "resize_type.width", "resize_type.height", "quality"],
                        node["widgets_values"]))
                graph = compare(page, Path(td), f"{name}-{dimensions}", doc)
                assert graph["4"]["inputs"] == {"seed": 123}
                opts = graph["2"]["inputs"]
                assert opts["quality"] == ("HIGH" if dimensions else "ULTRA")
                assert ("resize_type.width" in opts) == dimensions
                assert ("resize_type.scale" in opts) != dimensions
                if name == "BetterTestRTXNew":
                    assert opts["strength"] == 1 and opts["image_encoding"] == "8-bit RGB"
        browser.close()


if __name__ == "__main__":
    main()

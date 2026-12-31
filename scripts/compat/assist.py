"""原版重存合成图，只测试前端序列化，不连接任何语言或视觉服务。"""
import json
import tempfile
from pathlib import Path
from playwright.sync_api import sync_playwright
from compare import BASE, ROOT, compare


def main():
    with sync_playwright() as pw, tempfile.TemporaryDirectory(dir=ROOT / "target") as td:
        browser = pw.chromium.launch(channel="msedge", headless=True,
                                     args=["--disable-gpu", "--disable-background-networking"])
        page = browser.new_page()
        page.route("**/*", lambda r: r.continue_() if r.request.url.startswith(BASE + "/") else r.abort())
        page.goto(BASE + "/", wait_until="domcontentloaded")
        page.wait_for_function("""() => Boolean(window.app?.graph && app?.graphToPrompt
            && window.LiteGraph?.registered_node_types?.PromptExpand)""")
        folder = Path(td)
        doc = json.loads((ROOT / "examples/assistant.json").read_text("utf8"))
        for custom in (True, False):
            for n in doc["nodes"][1:3]:
                n["widgets_values"][1] = custom
            api = compare(page, folder, f"assistant-{custom}", doc)
            assert api["3"]["inputs"]["source_text"] == ["2", 0]
            assert api["3"]["inputs"]["custom_rule"] is custom
            assert api["3"]["inputs"]["seed"] == 833
        doc = json.loads((ROOT / "examples/tags.json").read_text("utf8"))
        for mode in ("custom", "optimal_calibrated"):
            doc["nodes"][1]["widgets_values"][2] = mode
            api = compare(page, folder, "tags-" + mode, doc)
            assert api["3"]["inputs"]["texts.text_1"] == ["2", 1]
        restored = json.loads((ROOT / "target/assist-restored.json").read_text("utf8"))
        api = compare(page, folder, "tags-restored", restored)
        assert api["3"]["inputs"] == {"only_unique_diff": False,
                                         "texts.text_0": ["2", 3], "texts.text_1": ["2", 1]}
        browser.close()


if __name__ == "__main__":
    main()

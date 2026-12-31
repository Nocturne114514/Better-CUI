"""在本机真实 VideoHelperSuite Web 扩展中切换格式并回读合成工作流，全程不排队。"""
from compare import ROOT, BASE, compare
from pathlib import Path
import json
import tempfile
from playwright.sync_api import sync_playwright


def main():
    with sync_playwright() as pw, tempfile.TemporaryDirectory(dir=ROOT / "target") as td:
        browser = pw.chromium.launch(channel="msedge", headless=True,
                                     args=["--disable-gpu", "--disable-background-networking"])
        page = browser.new_page(viewport={"width": 1440, "height": 900})
        page.route("**/*", lambda r: r.continue_() if r.request.url.startswith(BASE + "/") else r.abort())
        page.goto(BASE + "/", wait_until="domcontentloaded")
        page.wait_for_function("""() => Boolean(window.app?.graph && window.app?.graphToPrompt
            && window.LiteGraph?.registered_node_types?.VHS_VideoCombine)""")
        doc = json.loads((ROOT / "examples/vhs.json").read_text("utf8"))
        expected = compare(page, Path(td), "vhs-start", doc)
        assert expected["13"]["inputs"]["crf"] == 19
        for index, fmt in enumerate(["image/gif", "image/webp", "video/h264-mp4", "video/ffv1-mkv"]):
            saved = page.evaluate("""async fmt => {
                const node = app.graph.getNodeById(13)
                const format = node.widgets.find(w=>w.name==="format")
                format.value=fmt
                format.callback(fmt)
                const result = await app.graphToPrompt()
                return JSON.parse(JSON.stringify(result.workflow))
            }""", fmt)
            out = compare(page, Path(td), f"vhs-format-{index}", saved)["13"]["inputs"]
            assert out["format"] == fmt and "videopreview" not in out
            assert ("lossless" in out) == (fmt == "image/webp")
            assert ("crf" in out) == (fmt == "video/h264-mp4")
            print(fmt, sorted(out.keys()))
        # Rust 侧的切换产物以及真实上传后由帧率端口驱动的工作流。
        for index in range(4):
            saved = json.loads((ROOT / f"target/vhs-edit-{index}.json").read_text("utf8"))
            result = compare(page, Path(td), f"rust-switch-{index}", saved)
            if index == 3:
                assert result["13"]["inputs"]["crf"] == 21
        uploaded = json.loads((ROOT / "target/vhs-upload.json").read_text("utf8"))
        result = compare(page, Path(td), "vhs-upload", uploaded)
        assert result["3"]["inputs"]["frame_rate"] == ["2", 0]
        browser.close()


if __name__ == "__main__":
    main()

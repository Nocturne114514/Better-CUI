"""把受控背景和区域传给原版 Vue 画布，复测真实拖动、重放输入和按新尺寸缩放。"""
import copy
import io
import json
import tempfile
from pathlib import Path

from PIL import Image
from compare import BASE, ROOT, compile_graph, sync_playwright


def main():
    doc = json.loads((ROOT / "examples/boxes-input.json").read_text("utf8"))
    boxes = json.loads(doc["nodes"][6]["widgets_values"][0])
    with sync_playwright() as pw, tempfile.TemporaryDirectory(dir=ROOT / "target") as tmp:
        browser = pw.chromium.launch(channel="msedge", headless=True,
                                     args=["--disable-gpu", "--disable-background-networking"])
        page = browser.new_page()
        sizes = {"source.png": (768, 512), "resized.png": (1528, 263)}
        loaded = set()

        # 所有图片在内存合成，不写入历史和服务端设置。页面没有提交权限。
        def route(r):
            url = r.request.url
            if not url.startswith(BASE + "/") or "/prompt" in url:
                r.abort()
            elif "/settings" in url and r.request.method != "GET":
                r.fulfill(status=200, json={})
            elif "/view?" in url and (name := next((n for n in sizes if n in url), None)):
                buf = io.BytesIO()
                Image.new("RGB", sizes[name], (0, 50, 110)).save(buf, "PNG")
                loaded.add(name)
                r.fulfill(content_type="image/png", body=buf.getvalue())
            else:
                r.continue_()

        page.route("**/*", route)
        page.goto(BASE + "/", wait_until="domcontentloaded")
        page.wait_for_function("()=>!!window.app?.canvas && !!LiteGraph?.registered_node_types?.CreateBoundingBoxes")
        page.evaluate("""async d=>{
            await app.ui.settings.setSettingValue('Comfy.VueNodes.Enabled',true)
            await app.loadGraphData(d,true,true)
            app.canvas.ds.scale=1
            app.canvas.ds.offset[0]=-810
            app.canvas.ds.offset[1]=130
            app.canvas.setDirty(true,true)
        }""", doc)
        canvas = page.locator("canvas.rounded-sm").first
        canvas.wait_for(state="visible")
        page.wait_for_timeout(500)

        def values():
            return page.evaluate("""()=>app.graph.serialize().nodes.find(
                n=>n.type==='CreateBoundingBoxes').widgets_values""")

        def update(raw, filename="source.png"):
            output = dict(dims=[768, 512], input_bboxes=raw,
                          background_images=[dict(filename=filename, subfolder="", type="temp")])
            page.evaluate("v=>{app.nodeOutputs={'6':v}}", output)
            page.wait_for_timeout(450)
            assert filename in loaded
            return values()

        assert update(boxes) == [768, 512, boxes, boxes]
        frame = canvas.bounding_box()
        for x, y, down in [(128, 160, True), (160, 192, False)]:
            page.mouse.move(frame["x"] + x / 768 * frame["width"],
                            frame["y"] + y / 512 * frame["height"], steps=6)
            if down:
                page.mouse.down()
            else:
                page.mouse.up()
        page.wait_for_timeout(150)
        edited = copy.deepcopy(boxes)
        edited[0].update(x=96, y=128)
        assert values() == [768, 512, edited, boxes]
        assert update(boxes) == [768, 512, edited, boxes]
        incoming = copy.deepcopy(boxes)
        incoming[0].update(x=192)
        assert update(incoming) == [768, 512, incoming, incoming]
        print("vue_source x=64,96,192 drag=match unchanged=retained changed=adopted")
        resized = copy.deepcopy(incoming)
        for b in resized:
            for k in ["x", "width"]:
                b[k] *= 2
            for k in ["y", "height"]:
                b[k] //= 2
        assert update(incoming, "resized.png") == [1536, 256, resized, incoming]
        row = page.evaluate("async()=>JSON.parse(JSON.stringify(await app.graphToPrompt()))")
        assert compile_graph(row["workflow"], Path(tmp), "rescaled") == row["output"]
        print("vue_source natural=1528x263 snapped=1536x256 scaled=match last_incoming=raw api=match submitted=0")
        browser.close()


if __name__ == "__main__":
    main()

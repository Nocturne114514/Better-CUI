"""对照原版 Vue 节点中的真实指针事件。页面只访问本机测试服务，禁止排队。"""
import json
import os
import subprocess
import tempfile
from pathlib import Path

from compare import BASE, ROOT, EXE, compile_graph, sync_playwright

# 图像像素坐标。画框、移动、拉右下角、上边、左边、下边、右边、左上角和反向画框。
STEPS = [
    (512,288,736,416), (624,352,688,352), (800,416,928,448),
    (256,128,256,96), (96,320,64,320), (272,608,272,672),
    (416,320,480,320), (64,96,32,64), (480,64,384,32),
]


def record(page, doc, folder):
    page.evaluate("""async doc=>{
        await app.loadGraphData(doc,true,true)
        app.canvas.ds.scale=1
        app.canvas.ds.offset[0]=120
        app.canvas.ds.offset[1]=0
        app.canvas.setDirty(true,true)
    }""", doc)
    canvas = page.locator("canvas.rounded-sm").first
    canvas.wait_for(state="visible")
    page.wait_for_timeout(600)
    samples = []
    for points in STEPS:
        frame = canvas.bounding_box()
        assert frame and frame["width"] > 200
        def move(x, y):
            page.mouse.move(frame["x"] + x / 1024 * frame["width"],
                            frame["y"] + y / 768 * frame["height"], steps=5)
        move(*points[:2])
        page.mouse.down()
        move(*points[2:])
        page.mouse.up()
        page.wait_for_timeout(90)
        values = page.evaluate("""()=>app.graph.serialize().nodes.find(
            n=>n.type==='CreateBoundingBoxes').widgets_values[2]""")
        old = samples[-1]["expected"] if samples else doc["nodes"][0]["widgets_values"][2]
        assert values != old, ("gesture ignored", points)
        samples.append({"drag":points,"expected":values})
    path = folder / "box-cases.json"
    path.write_text(json.dumps(samples, ensure_ascii=False), "utf8")
    subprocess.run(["cargo","test","--release","--locked","--features","metrics","box_layout_browser"],
                   check=True, cwd=ROOT, env={**os.environ,"BETTER_CUI_BOX_CASES":str(path)})
    print(f"box_browser gestures={len(samples)} views=2 geometry=match metadata=match")
    row = page.evaluate("""async()=>JSON.parse(JSON.stringify(await app.graphToPrompt()))""")
    assert compile_graph(row["workflow"], folder, "resaved") == row["output"]
    print("box_resaved api=match submitted=0")

    # 反向检查 Rust 从执行图重建画布时保留了布局和端口。恢复后再由原版读取。
    restored = folder / "restored.json"
    subprocess.run([EXE, folder / "resaved.api.json", "--import-api", restored, "--server", BASE],
                   check=True, cwd=ROOT)
    reopened = json.loads(restored.read_text("utf8"))
    assert compile_graph(reopened, folder, "restored-check") == row["output"]
    browser_api = page.evaluate("""async doc=>{
        await app.loadGraphData(doc,true,true)
        return JSON.parse(JSON.stringify((await app.graphToPrompt()).output))
    }""", reopened)
    assert browser_api == row["output"]
    print("box_roundtrip rust=match browser=match submitted=0")


def main():
    doc = json.loads((ROOT / "examples/boxes.json").read_text("utf8"))
    with sync_playwright() as pw, tempfile.TemporaryDirectory(dir=ROOT/"target") as tmp:
        browser = pw.chromium.launch(channel="msedge", headless=True,
                                    args=["--disable-gpu","--disable-background-networking"])
        page = browser.new_page()
        # 更改渲染器只在本测试页面生效，不向后端保存设置。
        def route(r):
            if not r.request.url.startswith(BASE+"/") or "/prompt" in r.request.url:
                r.abort()
            elif "/settings" in r.request.url and r.request.method != "GET":
                r.fulfill(status=200, json={})
            else:
                r.continue_()
        page.route("**/*", route)
        page.goto(BASE+"/", wait_until="domcontentloaded")
        page.wait_for_function("()=>!!window.app?.canvas && !!LiteGraph?.registered_node_types?.CreateBoundingBoxes")
        page.evaluate("async()=>{await app.ui.settings.setSettingValue('Comfy.VueNodes.Enabled',true)}")
        record(page, doc, Path(tmp))
        browser.close()


if __name__=="__main__":
    main()

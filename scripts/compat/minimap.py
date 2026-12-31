"""用隔离版原始前端的鼠标事件测量小地图。只读项目示例，不执行节点或访问外站。"""
import json
import math
from playwright.sync_api import sync_playwright
from compare import BASE, ROOT


def check(page, dpr):
    page.route("**/*", lambda r: r.continue_() if r.request.url.startswith(BASE + "/") else r.abort())
    page.goto(BASE + "/", wait_until="domcontentloaded")
    page.wait_for_function("""() => window.app?.canvas && window.app?.graph
        && window.app?.loadGraphData && window.LiteGraph?.registered_node_types?.EmptyImage""")
    doc = json.loads((ROOT / "examples/minimap.json").read_text("utf8"))
    page.evaluate("""async doc => {
        await app.loadGraphData(doc, true, true)
        if (app.graph._nodes.length !== 6 || app.graph.links.size !== 5) throw Error('graph mismatch')
        app.canvas.ds.scale = 1
        app.canvas.setDirty(true, true)
    }""", doc)
    overlay = page.get_by_test_id("minimap-interaction-overlay")
    overlay.wait_for(state="visible", timeout=10000)
    page.wait_for_timeout(650)
    bounds = overlay.bounding_box()
    # 原版外框与内部坐标原点相差一个边框，交互用外框、内部逻辑尺寸为 250×200。
    panel = page.get_by_test_id("minimap-container").bounding_box()
    assert bounds["width"] >= 249
    mouse = page.mouse

    def at(x, y):
        mouse.move(panel["x"] + x, panel["y"] + y)

    def expect(label, x, y, z):
        page.wait_for_timeout(130)
        current = page.evaluate("""() => {
          const {ds, canvas} = app.canvas
          return [canvas.clientWidth/(2*ds.scale) - ds.offset[0],
                  canvas.clientHeight/(2*ds.scale) - ds.offset[1], ds.scale]
        }""")
        print(f"dpr={dpr} event={label} center={current[:2]} zoom={current[2]}", flush=True)
        assert all(math.isclose(a, b, abs_tol=0.01) for a, b in zip(current, (x, y, z)))

    at(125, 100)
    mouse.down()
    expect("center", 1000, 400, 1)
    at(170, 82)
    expect("drag", 1800, 80, 1)
    mouse.up()
    at(35, 127)
    mouse.wheel(0, -120)
    expect("zoom_in", -600, 880, 1.1)
    mouse.wheel(0, 120)
    expect("zoom_out", -600, 880, 0.99)
    at(125, 100)
    mouse.down()
    at(260, 100)
    mouse.up()
    expect("capture", 3400, 400, 0.99)


if __name__ == "__main__":
    with sync_playwright() as pw:
        browser = pw.chromium.launch(channel="msedge", headless=True,
                                     args=["--disable-gpu", "--disable-background-networking"])
        print("Edge", browser.version)
        for dpr in [1, 1.5]:
            page = browser.new_page(viewport={"width": 1440, "height": 900}, device_scale_factor=dpr)
            check(page, dpr)
            page.close()
        browser.close()


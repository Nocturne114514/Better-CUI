"""在原版空白会话中对照合成图的指针操作，不提交任务。
与 Rust 的 viewport_drag_keyboard_and_zoom 用相同世界坐标、缩放和指针位移。
"""
import json
from playwright.sync_api import sync_playwright
from compare import ROOT, BASE


def main():
    with sync_playwright() as pw:
        browser = pw.chromium.launch(channel="msedge", headless=True,
                                     args=["--disable-gpu", "--disable-background-networking"])
        page = browser.new_page(viewport={"width": 1440, "height": 900})
        page.route("**/*", lambda r: r.continue_() if r.request.url.startswith(BASE + "/") else r.abort())
        page.goto(BASE + "/", wait_until="domcontentloaded")
        page.wait_for_function("""() => Boolean(window.app?.graph && window.app?.canvas
            && window.app?.loadGraphData && window.LiteGraph?.registered_node_types?.EmptyImage)""")
        doc = json.loads((ROOT / "examples/gradient.json").read_text("utf8"))
        page.evaluate("""async doc => {
            await window.app.loadGraphData(doc,true,true)
            const c=window.app.canvas
            c.ds.scale=1
            c.ds.offset[0]=200
            c.ds.offset[1]=240
            c.setDirty(true,true)
        }""", doc)
        page.wait_for_timeout(600)

        def state():
            return page.evaluate("""() => {
                const c=window.app.canvas
                const n=window.app.graph.getNodeById(1)
                return {pos:[n.pos[0],n.pos[1]],zoom:c.ds.scale,
                    anchor:[750/c.ds.scale-c.ds.offset[0],450/c.ds.scale-c.ds.offset[1]]}
            }""")

        original = state()
        if original["pos"] != [0, 0] or original["zoom"] != 1:
            raise ValueError(f"Unexpected initial view {original}")
        page.mouse.move(275, 225)
        page.mouse.down()
        page.mouse.move(320, 255, steps=5)
        page.mouse.up()
        page.wait_for_timeout(350)
        dragged = state()
        page.keyboard.press("Control+z")
        page.wait_for_timeout(350)
        undo = state()
        page.keyboard.press("Control+Shift+z")
        page.wait_for_timeout(350)
        redo = state()
        page.mouse.move(750, 450)
        page.mouse.wheel(0, -120)
        page.wait_for_timeout(450)
        wheel = state()
        print(json.dumps(dict(original=original, dragged=dragged, undo=undo, redo=redo, wheel=wheel)))
        assert dragged["pos"] == [45, 30] and undo["pos"] == [0, 0] and redo["pos"] == [45, 30]
        assert abs(wheel["zoom"] - 1.1) < 0.0001
        assert max(abs(a-b) for a, b in zip(redo["anchor"], wheel["anchor"])) < 0.01
        browser.close()


if __name__ == "__main__":
    main()


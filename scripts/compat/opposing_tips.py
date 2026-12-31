"""只在隔离服务的原版页面上拖动两个方向相反的悬空线，不向后端排队。"""
import json
from compare import BASE, ROOT
from playwright.sync_api import sync_playwright


def exercise(page, doc, zoom, spacing, dx, flip):
    # 第一枚圆点固定在 (440, 24)。第二枚位于右侧，左手柄与第一枚的右手柄相对。
    params = page.evaluate("""async ([doc,z,d,flip]) => {
        doc.extra.reroutes[2].pos=[440+d,24]
        if(flip) doc.floatingLinks.reverse()
        await app.loadGraphData(doc,true,true)
        const g=app.graph,c=app.canvas
        c.ds.scale=z;c.ds.offset[0]=740/z-440;c.ds.offset[1]=470/z-24
        c.setDirty(true,true)
        const screen=([px,py])=>[740+(px-440)*z,470+(py-24)*z]
        return [screen(g.getNodeById(5).getInputPos(0)),screen(g.getNodeById(2).getOutputPos(0))]
    }""", [doc, zoom, spacing, flip])
    page.wait_for_timeout(170)
    start = (740 + dx * zoom, 470)
    dest = params[int(flip)]
    page.mouse.move(740, 300)
    page.mouse.move(*start)
    page.wait_for_timeout(70)
    hover = page.evaluate("""() => [...app.canvas._visibleReroutes].filter(r=>r.id!==1).map(
        r=>[r.id, r.inputSlot.hovering, r.outputSlot.hovering, r.inputSlot.showOutline,r.outputSlot.showOutline])""")
    page.mouse.down()
    page.mouse.move(*dest, steps=10)
    page.mouse.up()
    page.wait_for_timeout(100)
    actual = page.evaluate("()=>JSON.parse(JSON.stringify(app.graph.serialize()))")
    page.keyboard.press("Escape")
    moved = [p["id"] for p in actual["extra"].get("reroutes",[]) if p["id"] in (2,3)
             and abs(p["pos"][1]-24)>2]
    pending = [e["id"] for e in actual.get("floatingLinks",[])]
    # 深入另一枚圆点时圆心总是优先。两个手柄都可用时由绘制顺序决定。
    body = abs(spacing - dx) <= 10
    expected = [6,7] if body else [6] if flip else [7]
    assert moved == ([3] if body else []) and sorted(pending) == expected, (
        zoom, spacing, dx, flip, hover, moved, pending)
    if not body:
        active = [r[0] for r in hover if r[1] or r[2]]
        assert active and active[0] == (3 if flip else 2), (zoom, spacing, dx, flip, hover)
    return int(body)


def main():
    doc = json.loads((ROOT / "examples/floating.json").read_text("utf8"))
    with sync_playwright() as pw:
        browser = pw.chromium.launch(channel="msedge", headless=True,
                                     args=["--disable-gpu", "--disable-background-networking"])
        page = browser.new_page(viewport={"width": 1500, "height": 1000})
        page.route("**/*", lambda r: r.continue_() if r.request.url.startswith(BASE + "/") else r.abort())
        page.goto(BASE + "/", wait_until="domcontentloaded")
        page.wait_for_function("""() => Boolean(window.app?.graph && window.app?.graphToPrompt
            && window.LiteGraph?.registered_node_types?.Note
            && window.LiteGraph?.registered_node_types?.EmptyImage)""")
        count = moved = 0
        for z in (1, .55, 1.5):
            for d,x in [(16.65,16.65),(24,16.65),(24,12),(33.3,16.65),(40,16.65),(40,23.35),(48,24)]:
                for flip in (False,True):
                    moved += exercise(page, doc, z, d, x, flip)
                    count += 1
        browser.close()
        print(f"opposing_browser cases={count} bodies={moved} wires={count-moved} zooms=3 submitted=0")


if __name__ == "__main__":
    main()

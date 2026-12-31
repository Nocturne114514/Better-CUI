"""对照隔离后端的原版画布。只绘制合成图并重放手势，不提交任务。"""
import json
from compare import BASE, ROOT
from floating import signature
from playwright.sync_api import sync_playwright


# 在原版将端点、控制点和透明度交给 Canvas2D 时取样。同步绘制后立即还原，
# 不改写原版包，也不根据 Rust 端已经算好的连线推测曲线。
def trace(page, doc):
    return page.evaluate("""async doc=>{
        await app.loadGraphData(doc,true,true)
        const c=app.canvas,renderer=c.linkRenderer.pathRenderer,prev=renderer.drawLink,paths=[]
        c.ds.scale=.85;c.ds.offset[0]=126;c.ds.offset[1]=255
        renderer.drawLink=function(ctx,m,h){
            paths.push([m.id,m.startPoint,m.endPoint,m.controlPoints,ctx.globalAlpha,m.disabled,h.style.connectionWidth])
            return prev.call(this,ctx,m,h)
        }
        try {c.setDirty(true,true); c.draw(true,true)} finally {renderer.drawLink=prev}
        return paths
    }""", doc)


def geometry(page):
    reference = {}
    for name in ("stacked-reroutes", "floating", "floating-input"):
        doc = json.loads((ROOT / f"examples/{name}.json").read_text("utf8"))
        rows = []
        for edge, a, b, handles, alpha, disabled, width in trace(page, doc):
            assert disabled == (alpha < 1) and width == 3
            points = [[round(p["x"], 4), round(p["y"], 4)] for p in [a, *handles, b]]
            rows.append([int(edge), alpha, points])
        reference[name] = rows
    return reference


# 鼠标与触摸使用完全相同的原版端口、相机和画布坐标，区别只在输入事件。
def position(page, doc, mode, zoom):
    return page.evaluate("""async ([doc,mode,z])=>{
        await app.loadGraphData(doc,true,true)
        const g=app.graph,c=app.canvas
        const [x,y]=g.getReroute(2).pos
        const left=mode.endsWith("left"),body=mode==="body"
        const [u,v]=body?[x+60,y+60]:left?g.getNodeById(2).getOutputPos(0):g.getNodeById(8).getInputPos(0)
        c.ds.scale=z;c.ds.offset[0]=750/z-(x+u)/2;c.ds.offset[1]=480/z-(y+v)/2
        c.setDirty(true,true)
        const screen=(a,b)=>[(a+c.ds.offset[0])*z,(b+c.ds.offset[1])*z]
        if(mode.startsWith("drop"))return [screen(u,v),screen(x,y)]
        return [screen(x+(body?0:left?-16.65:16.65),y),screen(u,v)]
    }""", [doc, mode, zoom])


# 通过几次小幅移动让所有叠放点完成悬停更新。原版逐帧更新可见点，
# 直接瞬移后立刻按下可能尚未显示位于列表后方的左手柄。
def exercise(page, doc, mode, zoom):
    start, end = position(page, doc, mode, zoom)
    page.wait_for_timeout(160)
    page.mouse.move(*start, steps=4)
    for i in range(5):
        page.mouse.move(start[0], start[1] + 0.1 * (4 - i))
    page.wait_for_timeout(100)
    hover = page.evaluate("""()=>[...app.canvas._visibleReroutes].map(r=>[r.id,+r.inputSlot.hovering,+r.outputSlot.hovering])""")
    page.mouse.down()
    # 与 Rust 回放一致，移动圆点时第一步就越过浏览器的拖动阈值。
    page.mouse.move(*end, steps=4 if mode == "body" else 8)
    page.wait_for_timeout(120)
    drop = page.evaluate("()=>app.canvas.linkConnector.overReroute?.id")
    page.mouse.up()
    page.wait_for_timeout(100)
    actual = page.evaluate("()=>JSON.parse(JSON.stringify(app.graph.serialize()))")
    page.keyboard.press("Escape")
    return actual, hover, drop


def main():
    cases = json.loads((ROOT / "target/stackroute-cases.json").read_text("utf8"))
    assert len(cases) == 75
    blocked = mismatches = 0
    with sync_playwright() as pw:
        browser = pw.chromium.launch(
            channel="msedge", headless=True,
            args=["--disable-gpu", "--disable-background-networking"],
        )
        page = browser.new_page(viewport={"width": 1500, "height": 1000})
        page.route("**/*", lambda r: r.continue_() if r.request.url.startswith(BASE + "/") else r.abort())
        page.goto(BASE + "/", wait_until="domcontentloaded")
        page.wait_for_function("()=>Boolean(window.app?.graph && window.LiteGraph?.registered_node_types?.EmptyImage)")
        ref = json.loads((ROOT / "scripts/compat/stacked-curves.json").read_text("utf8"))
        assert geometry(page) == ref
        print("stacked_paths fixtures=3 segments=27 alpha=match controls=match", flush=True)
        for i, case in enumerate(cases):
            if i % 15 == 0:
                print(f"replay={i}/{len(cases)}", flush=True)
            mode, before, after = case["mode"], case["before"], case["after"]
            actual, hover, drop = exercise(page, before, mode, case["zoom"])
            if mode in ("left", "right"):
                order = [p[0] for p in hover if p[1 if mode == "left" else 2]]
                assert order and order[0] == after["extra"]["linkExtensions"][-1]["parentId"], (i, hover)
            if mode.startswith("drop"):
                # overReroute 只作诊断，提交后用实际保存的路径判定最终目标。
                blocked += int(before == after)
                winner = None if before == after else before["extra"]["reroutes"][0]["id"]
                mismatches += int(drop != winner)
            reopened = page.evaluate("""async d => {
                await app.loadGraphData(d,true,true)
                return JSON.parse(JSON.stringify(app.graph.serialize()))
            }""", after)
            assert signature(actual) == signature(after) == signature(reopened), (
                i, mode, signature(actual), signature(after), signature(reopened))
        browser.close()
    print(f"stacked_browser cases={len(cases)} blocked={blocked} hover_vs_drop={mismatches} "
          "topology=match reopen=match submitted=0")


if __name__ == "__main__":
    main()

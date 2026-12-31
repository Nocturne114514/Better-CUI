"""对照同一合成图的原版鼠标操作和 Rust 事件回放。仅使用隔离服务。
从 reroute_handles 导出的样本逐个载入，调用 graphToPrompt，不提交任务。
"""
import json
import tempfile
from pathlib import Path

from compare import BASE, ROOT, compare
from floating import signature
from playwright.sync_api import sync_playwright


def drag(page, graph, point, side, target, zoom=1.0):
    # 用原版的端口坐标定位。Rust 端独立计算，避免两边共用误差。
    params = page.evaluate("""async ([doc,point,side,target,z]) => {
        await app.loadGraphData(doc, true, true)
        const g=app.graph, c=app.canvas
        const r=g.getReroute(point), n=g.getNodeById(target)
        const [x,y]=r.pos
        let from=side==="left"?r.inputSlot.pos:side==="right"?r.outputSlot.pos:r.pos
        let to=side==="left"?n.getOutputPos(0):side==="right"?n.getInputPos(0):[x+60,y+60]
        c.ds.scale=z;c.ds.offset[0]=700/z-x;c.ds.offset[1]=480/z-y;c.setDirty(true,true)
        const screen=([px,py])=>[700+(px-x)*z,480+(py-y)*z]
        return [screen(from),screen(to)]
    }""", [graph, point, side, target, zoom])
    page.wait_for_timeout(280)
    page.mouse.move(*params[0], steps=9)
    page.wait_for_timeout(120)
    hover = page.evaluate("""() => [...app.canvas._visibleReroutes].map(
        r => [r.id, r.inputSlot.hovering, r.outputSlot.hovering])""")
    page.mouse.down()
    page.mouse.move(*params[1], steps=14)
    page.mouse.up()
    page.wait_for_timeout(200)
    actual = page.evaluate("()=>JSON.parse(JSON.stringify(app.graph.serialize()))")
    if side != "body":
        assert any(h[1 if side == "left" else 2] for h in hover), (point, side, hover)
    page.keyboard.press("Escape")
    return actual


def drop(page, graph, point, source, zoom):
    """从普通节点反向拖到圆心，独立核对原版的落点提示。"""
    start, dest = page.evaluate("""async ([doc,id,source,z]) => {
        await app.loadGraphData(doc, true, true)
        const g=app.graph,c=app.canvas
        const r=g.getReroute(id),n=g.getNodeById(source),[x,y]=r.pos
        const [sx,sy]=source===8?n.getInputPos(0):n.getOutputPos(0)
        // 以拖线中点定位，避免缩放时越过视口边缘触发平移。
        c.ds.scale=z;c.ds.offset[0]=750/z-(x+sx)/2;c.ds.offset[1]=480/z-(y+sy)/2
        c.setDirty(true,true)
        const screen=(u,v)=>[(u+c.ds.offset[0])*z,(v+c.ds.offset[1])*z]
        return [screen(sx,sy),screen(x,y)]
    }""", [graph, point, source, zoom])
    page.wait_for_timeout(230)
    page.mouse.move(*start, steps=5)
    page.wait_for_timeout(100)
    page.mouse.down()
    page.mouse.move(*dest, steps=14)
    page.wait_for_timeout(100)
    hover = page.evaluate("()=>app.canvas.linkConnector?.overReroute?.id")
    page.mouse.up()
    page.wait_for_timeout(150)
    actual = page.evaluate("()=>JSON.parse(JSON.stringify(app.graph.serialize()))")
    page.keyboard.press("Escape")
    # 从原输出接回同一根点没有变动，原版不显示高亮。接回子点则会切下旧前缀。
    assert hover == (None if source == 1 and point == 1 else point), (source, point, hover)
    return actual


def main():
    cases = json.loads((ROOT / "target/fork-cases.json").read_text("utf8"))
    assert len(cases) == 64
    with sync_playwright() as pw, tempfile.TemporaryDirectory(dir=ROOT / "target") as td:
        browser = pw.chromium.launch(channel="msedge", headless=True,
                                     args=["--disable-gpu", "--disable-background-networking"])
        page = browser.new_page(viewport={"width": 1500, "height": 1000})
        page.route("**/*", lambda r: r.continue_() if r.request.url.startswith(BASE + "/") else r.abort())
        page.goto(BASE + "/", wait_until="domcontentloaded")
        page.wait_for_function("""() => Boolean(window.app?.graph && window.app?.graphToPrompt
            && window.LiteGraph?.registered_node_types?.Note
            && window.LiteGraph?.registered_node_types?.EmptyImage)""")
        for i, case in enumerate(cases):
            # 原版直接拖动与 Rust 保存后在原版重开，分别取快照，避免只比较重开时修复后的图。
            if case["side"].startswith("drop-"):
                reference = drop(page, case["before"], case["point"], case["target"], case["zoom"])
            else:
                reference = drag(page, case["before"], case["point"], case["side"], case["target"], case["zoom"])
            api = page.evaluate("async () => JSON.parse(JSON.stringify((await app.graphToPrompt()).output))")
            result = case["after"]
            reopened = page.evaluate("""async doc => {
                await app.loadGraphData(doc, true, true)
                return JSON.parse(JSON.stringify(app.graph.serialize()))
            }""", result)
            assert signature(reference) == signature(result) == signature(reopened), (
                i, signature(reference), signature(result), signature(reopened))
            assert compare(page, Path(td), f"branch-{i}", result) == api, i
        browser.close()
        drops = sum(case["side"].startswith("drop-") for case in cases)
        assert drops == 27
        print(f"reroute_browser cases={len(cases)} from_node={drops} hover_drop=match "
              "pointer=match topology=match reopen=match api=match")


if __name__ == "__main__":
    main()

"""核对原版悬空路径、手柄接线、载入和重存后的拓扑。仅加载内置渐变图。
工作流由 Rust 测试 floating_browser_and_preview 生成，不读取用户目录。
"""
import json
import tempfile
from pathlib import Path

from compare import BASE, ROOT, compare, route_signature
from playwright.sync_api import sync_playwright


def signature(doc):
    # 高 DPI 下从逻辑坐标反算世界坐标有极小误差。边号和路径关联仍逐项核对。
    pending = sorted((e["id"], e["origin_id"], e["origin_slot"], e["target_id"],
                      e["target_slot"], e["type"], e["parentId"])
                     for e in doc.get("floatingLinks", []))
    table = doc.get("extra", {})
    points = sorted((p["id"], p.get("parentId"), tuple(round(x, 2) for x in p["pos"]),
                     sorted(p["linkIds"]), (p.get("floating") or {}).get("slotType"))
                    for p in table.get("reroutes", []))
    tails = sorted((e["id"], e.get("parentId")) for e in table.get("linkExtensions", []))
    return pending, points, tails, sorted(doc["links"])


def main():
    with sync_playwright() as pw, tempfile.TemporaryDirectory(dir=ROOT / "target") as td:
        browser = pw.chromium.launch(channel="msedge", headless=True,
                                     args=["--disable-gpu", "--disable-background-networking"])
        page = browser.new_page()
        page.route("**/*", lambda r: r.continue_() if r.request.url.startswith(BASE + "/") else r.abort())
        page.goto(BASE + "/", wait_until="domcontentloaded")
        page.wait_for_function("""() => Boolean(window.app?.graph && window.app?.graphToPrompt
            && window.LiteGraph?.registered_node_types?.EmptyImage)""")
        doc = json.loads((ROOT / "examples/gradient.json").read_text("utf8"))
        page.evaluate("async d => await app.loadGraphData(d,true,true)", doc)
        points = page.evaluate("""async ()=>{
            const g=app.graph,n=g.getNodeById(1),d=g.getNodeById(5)
            d.disconnectInput(1)
            const first=n.connectFloatingReroute([315,48],n.outputs[0])
            const second=n.connectFloatingReroute([440,24],n.outputs[0],first.id)
            const third=d.connectFloatingReroute([425,250],d.inputs[1])
            const c=app.canvas
            c.ds.scale=.85;c.ds.offset[0]=126;c.ds.offset[1]=185;c.setDirty(true,true)
            return [second.outputSlot.pos,third.inputSlot.pos,Array.from(d.getInputPos(0)),Array.from(g.getNodeById(2).getOutputPos(0))]
        }""")
        page.wait_for_timeout(450)
        pending = page.evaluate('()=>JSON.parse(JSON.stringify(app.graph.serialize()))')

        def drag(a, b):
            def screen(xy):
                return ((xy[0]+126)*.85,(xy[1]+185)*.85)
            page.mouse.move(*screen(a),steps=10)
            page.wait_for_timeout(230)
            page.mouse.down()
            page.mouse.move(*screen(b),steps=16)
            page.mouse.up()
            page.wait_for_timeout(400)
        drag(points[0], points[2])
        drag(points[1], points[3])
        connected = page.evaluate("()=>JSON.parse(JSON.stringify(app.graph.serialize()))")
        # 重新载入原版保存的悬空态，直接将输出线头拖到输入线头的圆心。
        handles = page.evaluate("""async d=>{
            await app.loadGraphData(d,true,true)
            const c=app.canvas
            c.ds.scale=.85;c.ds.offset[0]=126;c.ds.offset[1]=185;c.setDirty(true,true)
            return [app.graph.getReroute(2).outputSlot.pos, Array.from(app.graph.getReroute(3).pos)]
        }""", pending)
        page.wait_for_timeout(450)
        drag(*handles)
        joined = page.evaluate("()=>JSON.parse(JSON.stringify(app.graph.serialize()))")
        for stage, ref in [("pending", pending), ("joined", joined), ("connected", connected)]:
            rust = json.loads((ROOT / f"target/floating-{stage}.json").read_text("utf8"))
            reopened = page.evaluate("""async d => {
                await app.loadGraphData(d,true,true)
                return JSON.parse(JSON.stringify(app.graph.serialize()))
            }""", rust)
            if not signature(rust) == signature(ref) == signature(reopened):
                raise ValueError((stage, signature(rust), signature(ref), signature(reopened)))
            print(f"floating={stage} stubs={len(ref.get('floatingLinks', []))} "
                  f"links={len(ref['links'])} points=3 ids=match reload=match")
        expected = compare(page, Path(td), "floating-reference", connected)
        if compare(page, Path(td), "floating-rust", rust) != expected:
            raise ValueError("续接后的执行图发生变化")
        rust_joined = json.loads((ROOT / "target/floating-joined.json").read_text("utf8"))
        if compare(page, Path(td), "joined-reference", joined) != compare(page, Path(td), "joined-rust", rust_joined):
            raise ValueError("两个线头直接相接后的执行图发生变化")
        # 展开后的节点已经换号，不能用原始渐变图的 ID 比较。逐项核对原版重存
        # 是否保留固定端、父链和共享分支，再比较续接后的两端执行图。
        for stage in ("instance", "expanded", "reconnected", "fanout-instance",
                      "fanout-expanded", "fanout-reconnected"):
            migrated = json.loads((ROOT / f"target/floating-{stage}.json").read_text("utf8"))
            reopened = page.evaluate("""async d => {
                await app.loadGraphData(d,true,true)
                return JSON.parse(JSON.stringify(app.graph.serialize()))
            }""", migrated)
            if (signature(migrated) != signature(reopened)
                    or route_signature(migrated) != route_signature(reopened)):
                raise ValueError((stage, signature(migrated), signature(reopened)))
            print(f"floating={stage} stubs={len(migrated.get('floatingLinks', []))} "
                  f"links={len(migrated['links'])} points={len(signature(migrated)[1])} reload=match")
            if stage.endswith("reconnected"):
                api = compare(page, Path(td), "floating-" + stage, migrated)
                if stage == "fanout-reconnected":
                    if api != dragged_api:
                        raise ValueError("两个线头经原版拖动后执行图不同")
                    # 原版 1.58.5 接回输入线头时删除中间点。比较完整普通边和
                    # 两个线头的坐标、ID、引用，并单列两边保留的路径长度。
                    rust, native = signature(migrated), signature(dragged)
                    tips = [p for p in rust[1] if p[1] is None]
                    if (rust[3] != native[3] or len(tips) != 2 or len(rust[1]) != 8
                            or not all(p in native[1] for p in tips)
                            or not all(p in rust[1] for p in native[1])):
                        raise ValueError(("fanout-drag", rust, native))
                    print(f"floating=fanout-drag links=match tips=match api=match "
                          f"native_points={len(native[1])} rust_points={len(rust[1])}")
            elif stage == "fanout-instance":
                # 单独记录当前原版对未连接输入的处理。原版版本更替后不要求继续丢线。
                count = page.evaluate("""async id => {
                    await app.graph.unpackSubgraph(app.graph.getNodeById(id))
                    return app.graph.serialize().floatingLinks?.length || 0
                }""", migrated["nodes"][4]["id"])
                print(f"floating=fanout-native-unpack stubs={count}")
            elif stage == "fanout-expanded":
                handles = page.evaluate("""d => {
                    const g=app.graph,c=app.canvas
                    c.ds.scale=.85;c.ds.offset[0]=126;c.ds.offset[1]=185;c.setDirty(true,true)
                    return d.floatingLinks.map(e=>[g.getReroute(e.parentId).inputSlot.pos,
                        Array.from(g.getNodeById(e.target_slot+1).getOutputPos(0))])
                }""", migrated)
                page.wait_for_timeout(450)
                for handle in handles:
                    drag(*handle)
                dragged = page.evaluate("()=>JSON.parse(JSON.stringify(app.graph.serialize()))")
                if dragged.get("floatingLinks") or len(dragged["links"]) != 5:
                    raise ValueError("原版未接通两个悬空端")
                dragged_api = compare(page, Path(td), "fanout-drag", dragged)
                print("floating=fanout-drag stubs=0 links=5")
        browser.close()


if __name__ == "__main__":
    main()

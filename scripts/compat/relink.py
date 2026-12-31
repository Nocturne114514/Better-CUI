"""用实际鼠标在本机原版画布对照八种拖放。只载入合成图，不发送任务。
src/ui_tests.rs 的 relink_browser_and_fanout_preview 生成 Rust 侧结果。
"""
import json
import tempfile
from pathlib import Path

from compare import BASE, ROOT, compare
from picker import edges
from playwright.sync_api import sync_playwright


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
        # 每个三元组表示节点编号、目标种类和槽号。0 输入，1 输出，2 标题。
        for name, src, dst, free, shift in [
            ("occupied", (2, 1, 0), (5, 2, 0), [], False),
            ("free", (1, 1, 0), (5, 2, 0), [1], False),
            ("input", (5, 0, 0), (6, 0, 0), [], False),
            ("to-out", (5, 0, 0), (2, 1, 0), [], False),
            ("reverse", (5, 0, 0), (2, 2, 0), [0], False),
            ("shift", (1, 1, 0), (2, 1, 0), [], True),
            ("shiftbody", (1, 1, 0), (2, 2, 0), [], True),
            ("fanout", (1, 1, 0), (2, 1, 0), [], True),
        ]:
            pts = page.evaluate("""async ([d,start,end,free,fanout])=>{
                await app.loadGraphData(d,true,true)
                await new Promise(r=>setTimeout(r,150))
                const c=app.canvas,g=app.graph
                free.forEach(i=>g.getNodeById(5).disconnectInput(i))
                if(fanout) g.getNodeById(1).connect(0,g.getNodeById(6),0)
                c.ds.scale=0.85;c.ds.offset[0]=126;c.ds.offset[1]=185;c.setDirty(true,true)
                return [start,end].map(([id,kind,i])=>{
                    const n=g.getNodeById(id);
                    let [x,y]=kind==2?[n.pos[0]+72,n.pos[1]-14]:kind?n.getOutputPos(i):n.getInputPos(i)
                    return [(x+126)*0.85,(y+185)*0.85]
                })
            }""", [doc, src, dst, free, name == "fanout"])
            page.wait_for_timeout(230)
            if shift:
                page.keyboard.down("Shift")
            page.mouse.move(*pts[0])
            page.mouse.down()
            page.mouse.move(*pts[1], steps=12)
            page.mouse.up()
            if shift:
                page.keyboard.up("Shift")
            page.wait_for_timeout(160)
            ref = page.evaluate("()=>JSON.parse(JSON.stringify(app.graph.serialize()))")
            rust = json.loads((ROOT / f"target/relink-{name}.json").read_text("utf8"))
            reopened = page.evaluate("""async d=>{
                await app.loadGraphData(d,true,true)
                return JSON.parse(JSON.stringify(app.graph.serialize()))
            }""", rust)
            if not edges(ref) == edges(rust) == edges(reopened):
                raise ValueError((name, edges(ref), edges(rust), edges(reopened)))
            print(f"gesture={name} edges={len(ref['links'])} topology=match reopened=match")
            # 移动 destination 到预览后合成节点缺少必要输入，只核对编辑状态。
            if name == "input":
                continue
            expected = page.evaluate("""async d=>{
                await app.loadGraphData(d,true,true)
                return JSON.parse(JSON.stringify((await app.graphToPrompt()).output))
            }""", ref)
            if compare(page, Path(td), f"relink-{name}", rust) != expected:
                raise ValueError(f"{name} 的执行图不符")
        browser.close()


if __name__ == "__main__":
    main()

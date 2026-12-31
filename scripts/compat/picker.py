"""在隔离服务原版画布上实际拖线、输入、确认，核对 Rust 保存的端口拓扑。
仅打开合成图。反向场景中 ImageInvert 仍缺上游，不提交它，也不执行用户图。
"""
import json
import tempfile
import sys
from pathlib import Path

from playwright.sync_api import sync_playwright
from compare import BASE, ROOT, compare


def drag(page, reverse, query):
    doc = json.loads((ROOT / "examples/gradient.json").read_text("utf8"))
    pos = page.evaluate("""async ([doc,reverse]) => {
        await app.loadGraphData(doc,true,true)
        await new Promise(resolve=>setTimeout(resolve,250))
        const c=app.canvas
        const n=app.graph.getNodeById(reverse?5:1)
        if (reverse) n.disconnectInput(0)
        c.ds.scale=1
        c.ds.offset[0]=200
        c.ds.offset[1]=240
        c.setDirty(true,true)
        return Array.from(reverse?n.getInputPos(0):n.getOutputPos(0))
    }""", [doc, reverse])
    page.wait_for_timeout(600)
    pos = page.evaluate("""([x,y]) => {const d=app.canvas.ds;return [(x+d.offset[0])*d.scale,(y+d.offset[1])*d.scale]}""", pos)
    page.mouse.move(*pos)
    page.mouse.down()
    page.mouse.move(630, 365, steps=12)
    page.mouse.up()
    page.wait_for_function("""() => document.activeElement?.tagName==='INPUT'
        && document.activeElement.placeholder.length>0""", timeout=5000)
    page.keyboard.insert_text(query)
    page.wait_for_timeout(450)
    page.keyboard.press("Enter")
    page.wait_for_function("() => app.graph.getNodeById(7)?.type==='ImageInvert'", timeout=5000)
    return page.evaluate("()=>JSON.parse(JSON.stringify(app.graph.serialize()))")


def edges(doc):
    # 原版可能为同一节点分配不同的临时连接编号。用节点、端口和类型比较实际语义。
    nodes = sorted((int(n["id"]), n["type"]) for n in doc["nodes"])
    links = sorted((int(a), o, int(b), i, ty) for _, a, o, b, i, ty, *_ in doc["links"])
    return nodes, links


def main():
    with sync_playwright() as pw, tempfile.TemporaryDirectory(dir=ROOT / "target") as td:
        browser = pw.chromium.launch(channel="msedge", headless=True,
                                     args=["--disable-gpu", "--disable-background-networking"])
        # 原版保留上个标签的相机和图历史，分别使用独立临时浏览器上下文。
        # --typo 复核双方第一次连接后错拼、按回车的正向操作。默认命令保留原测试。
        typo = sys.argv[1:] == ["--typo"]
        for mode in (("forward",) if typo else ("forward", "reverse")):
            page = browser.new_page()
            page.route("**/*", lambda r: r.continue_() if r.request.url.startswith(BASE + "/") else r.abort())
            page.goto(BASE + "/", wait_until="domcontentloaded")
            page.wait_for_function("""() => Boolean(window.app?.graph && window.app?.graphToPrompt
                && window.LiteGraph?.registered_node_types?.EmptyImage)""")
            query = "imgeinvert" if typo else "ImageInvert"
            reference = drag(page, mode == "reverse", query)
            path = "target/searchqa-typo-forward.json" if typo else f"target/picker-{mode}.json"
            rust = json.loads((ROOT / path).read_text("utf8"))
            reopened = page.evaluate("""async doc => {
                await app.loadGraphData(doc,true,true)
                return JSON.parse(JSON.stringify(app.graph.serialize()))
            }""", rust)
            if not edges(reference) == edges(rust) == edges(reopened):
                raise ValueError((mode, edges(reference), edges(rust), edges(reopened)))
            print(f"{mode} query={query} links={len(rust['links'])} endpoints=match reopened=match")
            if mode == "forward":
                expected = compare(page, Path(td), "picker-browser", reference)
                if compare(page, Path(td), "picker-forward", rust) != expected:
                    raise ValueError("原版与 Rust 拖线生成的执行图不一致")
        run = json.loads((ROOT / "target/picker-run.json").read_text("utf8"))
        compare(page, Path(td), "picker-run", run)
        browser.close()


if __name__ == "__main__":
    main()

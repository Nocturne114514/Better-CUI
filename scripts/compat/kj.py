"""原版 KJNodes 插槽增删与执行图对照。只读取同一隔离测试生成的合成图。"""
from pathlib import Path
import json
import tempfile
from playwright.sync_api import sync_playwright
from compare import BASE, ROOT, compare

CLASSES = ["JoinStringMulti", "ImageBatchMulti", "MaskBatchMulti", "ImageAddMulti",
           "CrossFadeImagesMulti", "TransitionImagesMulti", "ImageConcatMulti", "ConditioningMultiCombine"]


def compare_kj(page, folder, name):
    def load(count):
        graph = json.loads((ROOT / f"target/kj-{name}-{count}.json").read_text("utf8"))
        assert graph["nodes"][3]["type"] == name
        return graph

    three, two = load(3), load(2)
    # 先在原版独立创建新节点，调用真实按钮回调。随后读取 Rust 文件并缩减，
    # 检查上游能否恢复额外插槽以及第三条边是否随端口删除。
    ref = page.evaluate("""async d => {
        app.graph.clear()
        const n = LiteGraph.createNode(d.nodes[3].type)
        app.graph.add(n)
        const fields = Object.fromEntries(n.widgets.map(w=>[w.name,w]))
        fields.inputcount.value = 3
        fields["Update inputs"].callback()
        const sockets = n.inputs.map(p=>[p.name,p.type])
        const defaults = n.serialize().widgets_values
        await app.loadGraphData(d,true,true)
        const node = app.graph.getNodeById(4)
        node.widgets.find(w=>w.name==="inputcount").value = 2
        node.widgets.find(w=>w.name==="Update inputs").callback()
        const {output,workflow} = await app.graphToPrompt()
        return JSON.parse(JSON.stringify({sockets,defaults,output,links:workflow.links.length}))
    }""", three)
    created = three["nodes"][3]
    assert ref["sockets"] == [[p["name"], p["type"]] for p in created["inputs"]], (name, ref["sockets"])
    defaults = ref["defaults"]
    if name == "JoinStringMulti":
        defaults[1] = " · "  # 测试主动更改了分隔符
    if name == "CrossFadeImagesMulti":
        assert defaults[2] == 1
        defaults[2] = 2  # 避开固定版本默认一帧时的除零错误
    assert defaults == created["widgets_values"], (name, defaults, created["widgets_values"])
    assert ref["links"] == len(two["links"]), name
    compare(page, folder, name + "-3", three)
    assert compare(page, folder, name + "-2", two) == ref["output"], name
    print(f"{name} add_slots=match shrink=match")


if __name__ == "__main__":
    with sync_playwright() as pw, tempfile.TemporaryDirectory(dir=ROOT/"target") as td:
        browser = pw.chromium.launch(channel="msedge", headless=True,
                                     args=["--disable-gpu", "--disable-background-networking"])
        page = browser.new_page(viewport={"width": 1440, "height": 900})
        page.route("**/*", lambda r: r.continue_() if r.request.url.startswith(BASE + "/") else r.abort())
        page.goto(BASE + "/", wait_until="domcontentloaded")
        page.wait_for_function("""() => Boolean(window.app?.graph && window.app?.graphToPrompt
            && window.app?.loadGraphData && window.LiteGraph?.registered_node_types?.JoinStringMulti)""")
        for name in CLASSES:
            compare_kj(page, Path(td), name)
        browser.close()


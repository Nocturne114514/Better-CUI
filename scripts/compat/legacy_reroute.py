"""用原版前端的节点和连线事件复核旧 Reroute 的动态类型。只加载合成图。"""
import json
import argparse
import tempfile
from pathlib import Path

from compare import BASE, ROOT, compare, compile_graph
from playwright.sync_api import sync_playwright

def signature(doc):
    """原版会把没有输出的空列表重存为 null。只忽略这一表示差异。"""
    nodes = []
    for n in doc["nodes"]:
        if n["type"] != "Reroute":
            continue
        inp, out = n["inputs"][0], n["outputs"][0]
        nodes.append((n["id"], n["size"], n["properties"]["showOutputText"],
                      inp["type"], inp["link"], inp.get("widget"),
                      out["type"], out["name"], out.get("links") or []))
    return sorted(nodes), sorted(doc["links"])


def sample(page, execute):
    """每次核对合成分线样例的整个执行图。显式要求执行时只排队本地无模型渐变。"""
    with tempfile.TemporaryDirectory(dir=ROOT/"target") as tmp:
        folder = Path(tmp)
        sample_doc = json.loads((ROOT/"examples/legacy-route.json").read_text("utf8"))
        reference = compare(page, folder, "route-legacy", sample_doc)
        assert len(reference) == 6
        if execute:
            from numeric_widgets import render_gradient
            original = json.loads((ROOT/"examples/gradient.json").read_text("utf8"))
            direct = compile_graph(original, folder, "direct")
            routed = compile_graph(sample_doc, folder, "routed")
            assert routed == reference
            expected = render_gradient(direct, False)
            actual = render_gradient(routed, False)
            assert expected == actual
            print(f"legacy_sample pixels={len(actual)//3} rgb=match fixture_submitted=2")


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("--execute-gradient", action="store_true", help="在隔离后端执行并比较两张内置渐变图")
    args = parser.parse_args()
    doc = json.loads((ROOT / 'examples/reroutes.json').read_text('utf8'))
    with sync_playwright() as pw:
        browser = pw.chromium.launch(channel="msedge", headless=True,
                                     args=["--disable-gpu", "--disable-background-networking"])
        page = browser.new_page(viewport={"width": 1500, "height": 1000})
        page.route("**/*", lambda r: r.continue_() if r.request.url.startswith(BASE + "/") else r.abort())
        page.goto(BASE + "/", wait_until="domcontentloaded")
        page.wait_for_function("""() => Boolean(window.app?.graph && window.app?.graphToPrompt
            && window.LiteGraph?.registered_node_types?.Reroute
            && window.LiteGraph?.registered_node_types?.EmptyImage)""")
        page.evaluate("async d=>await app.loadGraphData(d,true,true)",doc)
        page.wait_for_timeout(350)
        result = page.evaluate("""() => {
            const g=app.graph, node=i=>g.getNodeById(i), r=node(7)
            const out=[]
            function snap(label) {
                out.push({tag:label,doc:JSON.parse(JSON.stringify(g.serialize()))})
            }
            snap("loaded")
            const menu=[];r.getExtraMenuOptions(app.canvas,menu)
            menu[0].callback();snap("show")
            r.disconnectInput(0);snap("detach")
            node(3).connect(0,r,0);snap("mask")
            node(4).disconnectInput(0)
            r.connect(0,node(4),0);snap("branch")
            const rr=LiteGraph.createNode("Reroute");g.add(rr)
            rr.properties.showOutputText=true
            r.connect(0,rr,0);snap("chain")
            node(1).connect(0,r,0);snap("image")
            rr.connect(0,node(5),1);snap("image-out")
            r.disconnectInput(0);snap("image-off")
            const s=LiteGraph.createNode("PrimitiveString");g.add(s)
            s.connect(0,r,0);snap("string")
            const t=LiteGraph.createNode("CLIPTextEncode");g.add(t)
            let idx=t.inputs.findIndex(s=>s.name==='text')
            rr.connect(0,t,idx);snap("text")
            r.disconnectInput(0);snap("text-off")
            return out
        }""")
        page.evaluate("async d=>await app.loadGraphData(d,true,true)",doc)
        page.wait_for_timeout(250)
        result += page.evaluate("""() => {
            const g=app.graph, r=g.getNodeById(7), out=[]
            function snap(label) {
                out.push({tag:label,doc:JSON.parse(JSON.stringify(g.serialize()))})
            }
            const menu=[];r.getExtraMenuOptions(app.canvas,menu)
            menu[0].callback()
            r.disconnectInput(0)
            r.disconnectOutput(0);snap("empty")
            r.connect(0,g.getNodeById(5),1);snap("end-image")
            r.connect(0,g.getNodeById(4),0);snap("end-mix")
            return out
        }""")
        cases = json.loads((ROOT / "target/legacyfix-cases.json").read_text("utf8"))
        assert len(result) == len(cases) == 15
        for stage, rust in zip(result,cases):
            tag = stage["tag"]
            assert tag == rust["tag"]
            expected = signature(stage["doc"])
            assert expected == signature(rust["doc"]), (tag,expected,signature(rust["doc"]))
            reopened = page.evaluate("""async data => {
                await app.loadGraphData(data,true,true)
                await new Promise(resolve=>requestAnimationFrame(()=>requestAnimationFrame(resolve)))
                return JSON.parse(JSON.stringify(app.graph.serialize()))
            }""",rust["doc"])
            assert signature(reopened) == expected, (tag,expected,signature(reopened))
            print(f"legacy_stage={tag} direct=match resaved=match",flush=True)
        sample(page, args.execute_gradient)
        browser.close()
        print(f"legacy_browser cases={len(cases)} types=match labels=match widths=match "
              "widgets=match links=match stage_submitted=0")


if __name__ == "__main__":
    main()

"""在原版前端比较实际动态端口和 MOSS 摘要。只读取合成图，不提交任何工作流。"""
import json
import tempfile
from pathlib import Path
from playwright.sync_api import sync_playwright
from compare import BASE, ROOT, compare, compile_graph


def main():
    with sync_playwright() as pw, tempfile.TemporaryDirectory(dir=ROOT / "target") as td:
        browser = pw.chromium.launch(channel="msedge", headless=True,
                                     args=["--disable-gpu", "--disable-background-networking"])
        page = browser.new_page()
        page.route("**/*", lambda r: r.continue_() if r.request.url.startswith(BASE + "/") else r.abort())
        page.goto(BASE + "/", wait_until="domcontentloaded")
        page.wait_for_function("""() => Boolean(window.app?.graph && app?.graphToPrompt
            && window.LiteGraph?.registered_node_types?.MOSSMergePreset)""")
        folder = Path(td)
        for i in range(5):
            case = 0 if i == 4 else i
            doc = json.loads((ROOT / f"target/moss-api-{case}.json").read_text("utf8"))
            # 强度为零会掩盖预设表错误，再对照一次满强度的 Base-preserve。
            if i == 4:
                doc["nodes"][0]["widgets_values"][1] = 1.0
            # 屏蔽已有摘要，强制插件和 Rust 都从参数重建；旧值相同无法证明算法相同。
            original = doc["nodes"][0]["widgets_values"][2]
            doc["nodes"][0]["widgets_values"][2] = "stale"
            info, visible = page.evaluate("""async d=>{
                await app.loadGraphData(d,true,true)
                const n=app.graph.getNodeById(1)
                await new Promise(r=>setTimeout(r,360))
                if(!n._mossMergePresetInstalled) throw Error("MOSS widget missing")
                return [n.widgets.find(w=>w.name==="merge_info").value,n.widgets.filter(w=>!w.hidden).length]
            }""", doc)
            fresh = compile_graph(doc, folder, f"moss-refresh-{i}")["1"]["inputs"]["merge_info"]
            assert fresh == info, (i, fresh, info)
            if i == 4:
                assert "L41=0.52" in info
            else:
                assert original == info, (i, original, info)
            assert visible == (54 if i == 3 else 3), visible
            doc["nodes"][0]["widgets_values"][2] = info
            api = compare(page, folder, "moss-" + str(i), doc)
            assert api["1"]["inputs"]["merge_info"] == info
            print(f"moss={i} visible={visible} info=match stale_refresh=match")
        doc = json.loads((ROOT / "examples/image-compare.json").read_text("utf8"))
        api = compare(page, folder, "compare-images", doc)
        assert api["6"]["inputs"]["compare_view"] == {"__value__": ["", ""]}
        # 实际删去第一个输入，再挂到新的空位。后续连线随之压缩。
        states = page.evaluate("""async d=>{
            await app.loadGraphData(d,true,true)
            const g=app.graph,b=g.getNodeById(7),a=g.getNodeById(1)
            const frame=()=>new Promise(r=>requestAnimationFrame(()=>requestAnimationFrame(r)))
            const snapshot=()=>b.inputs.map(p=>[p.name,p.link])
            await frame()
            const initial=snapshot()
            b.disconnectInput(0)
            await frame()
            const removed=snapshot()
            a.connect(0,b,1)
            await frame()
            return [initial,removed,snapshot(),JSON.parse(JSON.stringify(g.serialize()))]
        }""", doc)
        assert [len(s) for s in states[:3]] == [3, 2, 3], states[:3]
        assert states[1][0] == ["images.image0", 7], states[1]
        api = compare(page, folder, "compare-compacted", states[3])
        assert api["7"]["inputs"] == {"images.image0": ["2", 0], "images.image1": ["1", 0]}
        print("compare_view=match autogrow=3,2,3 order=match")
        browser.close()


if __name__ == "__main__":
    main()

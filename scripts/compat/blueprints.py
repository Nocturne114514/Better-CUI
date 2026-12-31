"""用原版发布一个子图，Rust 读取并另行发布，再在全新原版会话中展开 Rust 蓝图。"""
import json
from pathlib import Path
import subprocess
from tempfile import TemporaryDirectory

from playwright.sync_api import sync_playwright
from node_stars import ROOT, URL, check


def browser(account, publish):
    with sync_playwright() as pw:
        chrome = pw.chromium.launch(channel="msedge", headless=True,
            args=["--disable-gpu", "--disable-background-networking"])
        page = chrome.new_page(viewport={"width":1600, "height":1000}, locale="zh-CN")
        page.route("**/*", lambda r: r.continue_() if r.request.url.startswith(URL+"/")
                   and "/prompt" not in r.request.url else r.abort())
        page.add_init_script(f"localStorage['Comfy.userId']={json.dumps(account)};localStorage['Comfy.userName']='镜头组'")
        page.goto(URL, wait_until="domcontentloaded")
        page.wait_for_function("()=>Boolean(window.app?.graph && window.LiteGraph?.registered_node_types?.EmptyImage)")
        page.wait_for_function("""()=>{
            const stores=document.querySelector('[data-v-app]')?.__vue_app__?.config.globalProperties.$pinia?._s
            window.library=stores?.get('subgraph')
            return Boolean(window.library)
        }""")
        page.wait_for_timeout(1100)
        page.keyboard.press("Escape")
        if publish:
            lib=ROOT/'target/comfy-test/blueprints'
            edges={}
            for name in ['Depth to Video (ltx 2.0)', 'Pose to Video (LTX 2.0)','Image Inpainting (Qwen-image)','Image Outpainting (Qwen-Image)','Image Upscale(Z-image-Turbo)','Image to Gaussian Splat (TripoSplat)','Text to Image (Qwen-Image 2512)']:
                doc=json.loads((lib/(name+'.json')).read_bytes())
                outcome=page.evaluate("""doc=>{
                    app.graph.clear()
                    const b=app.canvas._deserializeItems({nodes:doc.nodes,subgraphs:doc.definitions.subgraphs},{position:[420,300]}).nodes.values().next().value
                    return app.canvas._serializeItems([b])
                }""",doc)
                edges[name]=outcome
            data = json.loads((ROOT/'examples/routed-subgraph.json').read_bytes())
            page.evaluate("""async ([data,name])=>{
                await app.loadGraphData(data)
                const node=app.graph._nodes.find(n=>n.subgraph)
                app.canvas.deselectAll()
                app.canvas.select(node)
                await library.publishSubgraph(name)
            }""",[data,account])
        else:
            page.wait_for_function("""()=>{
                try {return !!library.getBlueprint('SubgraphBlueprint.合成 A+#1')}
                catch {return false}
            }""",timeout=12000)
            result=page.evaluate("""()=>{
                const bp=library.getBlueprint('SubgraphBlueprint.合成 A+#1')
                app.graph.clear()
                const fragment={nodes:bp.nodes,subgraphs:bp.definitions.subgraphs}
                const a=app.canvas._deserializeItems(structuredClone(fragment),{position:[400,180]}).nodes.values().next().value
                const b=app.canvas._deserializeItems(structuredClone(fragment),{position:[900,180]}).nodes.values().next().value
                return {title:a.title,independent:a.subgraph!==b.subgraph,
                    pos:[...a.pos],nodes:a.subgraph.nodes.length,links:app.canvas._serializeItems([a]).subgraphs[0].links.length,
                    inputs:a.inputs.length,outputs:a.outputs.length}
            }""")
            print("original_reopen", result,flush=True)
            assert result["title"]=="合成 A+#1" and result["independent"] and result["pos"]==[400,180]
            chrome.close()
            return result
        chrome.close()
        return edges


def exercise(user, account, env):
    reference=user.parent/"reference.json"
    reference.write_text(json.dumps(browser(account,True)),"utf8")
    first=user/account/"subgraphs"/(account+".json")
    before=first.read_bytes()
    print("original_publish ok",flush=True)
    subprocess.run(["cargo","test","--locked","--offline","--release","--features","metrics",
        "blueprint_server","--","--ignored","--nocapture"],cwd=ROOT,check=True,
        env={**env,"BETTER_CUI_BLUEPRINT_USER":account,"BETTER_CUI_BLUEPRINT_EDGES":str(reference)})
    actual=browser(account,False)
    assert first.read_bytes()==before
    raw=json.loads(before)
    definition=raw["definitions"]["subgraphs"][0]
    assert actual["nodes"]==len(definition["nodes"]) and actual["links"]==len(definition["links"])
    assert actual["inputs"]==len(raw["nodes"][0]["inputs"]) and actual["outputs"]==len(raw["nodes"][0]["outputs"])
    print("blueprint_roundtrip nodes=match links=match ports=match original=unchanged submitted=0")


if __name__=="__main__":
    with TemporaryDirectory(prefix="better-cui-blueprints-") as tmp:
        check(Path(tmp), exercise)

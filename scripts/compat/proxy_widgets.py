"""对照原版加载旧代理、迁移重存和展开，测试仅使用仓库示例和本机隔离服务。"""
import copy
import json
import os
import subprocess
import tempfile
from pathlib import Path

from playwright.sync_api import sync_playwright

from compare import BASE, ROOT, compile_graph


def cases():
    def read(stem):
        return json.loads((ROOT / f"examples/proxy-{stem}.json").read_text("utf8"))

    yield "scale", read("scale"), 2
    yield "routes", read("routes"), 7
    prefixed = read("routes")
    host = prefixed["nodes"][4]
    host["properties"]["proxyWidgets"] = [["4", "4: left"], ["4", "top"]]
    host["widgets_values"] = [120, 34]
    yield "prefix", prefixed, 7
    zeros = read("routes")
    zeros["nodes"][4]["widgets_values"] = [0, False, 0]
    yield "zeros", zeros, 7
    compressed = read("scale")
    # 旧图中未接线的控件槽可能不保存，恢复时不能移动已连线的槽。
    inner = compressed["definitions"]["subgraphs"][0]["nodes"][1]
    inner["inputs"] = inner["inputs"][:3]
    yield "omitted", compressed, 2
    combo = read("scale")
    host = combo["nodes"][1]
    host["properties"]["proxyWidgets"] = [["6", "width"], ["6", "height"], ["6", "crop"]]
    host["widgets_values"] = [384, 240, "center"]
    yield "combo", combo, 2
    for name, values in [("missing", [512]), ("null", [512, None])]:
        doc = read("scale")
        doc["nodes"][1]["widgets_values"] = values
        yield name, doc, 2

    # 两个实例共用一个定义，展开第一个时仍保留第二个的独立设置与输出。
    shared = read("scale")
    host, preview = copy.deepcopy(shared["nodes"][1:3])
    host.update(id=12, widgets_values=[640, 512])
    host["inputs"][0]["link"] = 8
    host["outputs"][0]["links"] = [9]
    preview.update(id=13)
    preview["inputs"][0]["link"] = 9
    shared["nodes"][0]["outputs"][0]["links"].append(8)
    shared["nodes"].extend([host, preview])
    shared["links"].extend([[8, 1, 0, 12, 0, "IMAGE"], [9, 12, 0, 13, 0, "IMAGE"]])
    shared.update(last_node_id=13, last_link_id=9)
    yield "shared", shared, 2


# 只读取合成图的执行参数，不调用 queuePrompt。加载旧图时原版会自动提升代理控件。
REFERENCE = """async ({doc,id})=>{
 await app.loadGraphData(doc,true,true)
 const copy=async()=>JSON.parse(JSON.stringify(await app.graphToPrompt()))
 const packed=await copy()
 const g=app.canvas.graph
 const h=g.getNodeById(id)
 const widgets=h.widgets.map(w=>[w.name,w.value])
 g.unpackSubgraph(h)
 return {packed,widgets,unpacked:await copy()}
}"""


def verify():
    with sync_playwright() as pw, tempfile.TemporaryDirectory(dir=ROOT / "target") as temp:
        folder = Path(temp)
        browser = pw.chromium.launch(channel="msedge", headless=True,
                                     args=["--disable-gpu", "--disable-background-networking"])
        page = browser.new_page()
        page.route("**/*", lambda r: r.continue_() if r.request.url.startswith(BASE + "/")
                   and "/prompt" not in r.request.url else r.abort())
        page.goto(BASE + "/", wait_until="domcontentloaded")
        page.wait_for_function("() => !!window.app?.canvas && !!LiteGraph?.registered_node_types?.ImageScale")
        refs = {}
        for tag, doc, node in cases():
            refs[tag] = page.evaluate(REFERENCE, dict(doc=doc, id=node))
            (folder / f"{tag}.case").write_text(json.dumps(doc), "utf8")
        subprocess.run(["cargo", "test", "--release", "--locked", "proxy_browser_cases"],
                       check=True, cwd=ROOT, env={**os.environ, "BETTER_CUI_PROXY_CASES": temp})
        for tag, ref in refs.items():
            for stage, ext in [("packed", "migrated"), ("unpacked", "unpacked")]:
                expected = ref[stage]["output"]
                doc = json.loads((folder / f"{tag}.{ext}").read_text("utf8"))
                api = compile_graph(doc, folder, tag + ext)
                assert api == expected, (tag, stage, "rust", api, expected)
                # 两种格式都在原版重新打开，检查 Rust 没有写入仅本程序能解释的字段。
                reopened = page.evaluate("""async doc => {
                    await app.loadGraphData(doc, true, true)
                    return JSON.parse(JSON.stringify((await app.graphToPrompt()).output))
                }""", doc)
                assert reopened == expected, (tag, stage, "browser", reopened, expected)
            print(f"proxy_case={tag} fields={len(ref['widgets'])} packed=match unpacked=match reopen=match")
        browser.close()


if __name__ == "__main__":
    verify()


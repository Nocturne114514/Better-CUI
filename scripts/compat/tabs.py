"""原版在三个本地标签间切换，检查画布和重存执行图。只对合成文件操作，阻断提交。"""
import json
import tempfile
from pathlib import Path
from playwright.sync_api import sync_playwright
from compare import BASE, ROOT, compile_graph


def verify():
    names = ["gradient", "batch", "h3-controls"]
    docs = {k: json.loads((ROOT / f"examples/{k}.json").read_text("utf-8-sig")) for k in names}
    with sync_playwright() as pw, tempfile.TemporaryDirectory(dir=ROOT / "target") as temp:
        browser = pw.chromium.launch(channel="msedge", headless=True,
                                     args=["--disable-gpu", "--disable-background-networking"])
        page = browser.new_page()
        page.route("**/*", lambda r: r.continue_() if r.request.url.startswith(BASE + "/")
                   and "/prompt" not in r.request.url else r.abort())
        page.goto(BASE + "/", wait_until="domcontentloaded")
        page.wait_for_function("() => !!window.app?.graph && !!LiteGraph?.registered_node_types?.SpectrumApplyMiniMaxH3")
        get = """async()=>{const {workflow,output}=await app.graphToPrompt();
            return JSON.parse(JSON.stringify({workflow,output}));}"""
        initial = {}
        for k, doc in docs.items():
            page.evaluate("async ([doc,name])=>{await app.loadGraphData(doc,true,true,name)}", [doc, k])
            initial[k] = page.evaluate(get)["output"]
        for i, k in enumerate(["batch", "gradient", "h3-controls", "gradient", "batch"]):
            page.get_by_text(k, exact=True).first.click()
            page.wait_for_function("n=>app.graph._nodes.length===n", arg=len(docs[k]["nodes"]))
            after = page.evaluate(get)
            assert after["output"] == initial[k], k
            for suffix, doc in [("original", docs[k]), ("resaved", after["workflow"])]:
                rust = compile_graph(doc, Path(temp), f"tabs-{i}-{suffix}")
                if rust != initial[k]:
                    raise ValueError((k, suffix, [n for n in rust if rust[n] != initial[k].get(n)]))
            print(f"tabs_browser index={i} case={k} api_nodes={len(initial[k])} original=match resaved=match")
        browser.close()


if __name__ == "__main__":
    verify()


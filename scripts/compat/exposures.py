"""原版独立打包双路图像，对照 Rust 的预览来源、重存和执行图。
仅传递仓库的合成图。测试端口固定为 18189，浏览器不提交任何任务。
"""
import json
import os
import subprocess
import tempfile
from pathlib import Path

from playwright.sync_api import sync_playwright

from compare import BASE, ROOT, compare


def routes(d):
    result = {}
    for graph in [d, *d["definitions"]["subgraphs"]]:
        for n in graph["nodes"]:
            exposed = n.get("properties", {}).get("previewExposures")
            if exposed:
                result[n["id"]] = exposed
    return result


def verify():
    with sync_playwright() as pw, tempfile.TemporaryDirectory(dir=ROOT / "target") as tmp:
        folder = Path(tmp)
        env = {**os.environ, "BETTER_CUI_EXPOSURE_CASES": tmp}
        for k in ["BETTER_CUI_TEST_SERVER", "BETTER_CUI_TEXT_WORKFLOWS"]:
            env.pop(k, None)
        subprocess.run(["cargo", "test", "--release", "--locked", "exposed_local_and_live"],
                       cwd=ROOT, env=env, check=True)
        browser = pw.chromium.launch(channel="msedge", headless=True,
                                     args=["--disable-gpu", "--disable-background-networking"])
        page = browser.new_page()
        page.route("**/*", lambda r: r.continue_() if r.request.url.startswith(BASE + "/")
                   and "/prompt" not in r.request.url else r.abort())
        page.goto(BASE + "/", wait_until="domcontentloaded")
        page.wait_for_function("() => !!window.app?.canvas && !!LiteGraph?.registered_node_types?.PreviewImage")
        src = json.loads((ROOT / "examples/branches.json").read_text("utf8"))
        native = page.evaluate("""async d=>{
            await app.loadGraphData(d,true,true)
            const g=app.graph
            g.convertToSubgraph(new Set([6,7,8,9].map(i=>g.getNodeById(i))))
            await new Promise(r=>requestAnimationFrame(r))
            return JSON.parse(JSON.stringify(await app.graphToPrompt()))
        }""",src)
        for name in ["exposed", "nested"]:
            doc = json.loads((folder / f"{name}.json").read_text("utf8"))
            api = compare(page, folder, name, doc)
            saved = page.evaluate("""async d=>{
                await app.loadGraphData(d,true,true)
                return JSON.parse(JSON.stringify((await app.graphToPrompt()).workflow))
            }""",doc)
            assert routes(saved) == routes(doc), (name,routes(saved),routes(doc))
            if name == "exposed":
                assert routes(doc) == routes(native["workflow"])
                assert api == native["output"]
                assert set(routes(doc)) == {10} and len(routes(doc)[10]) == 2
            else:
                assert set(routes(doc)) == {10,11}
                assert "10:11:6" in api and "10:9" in api
            print(f"exposed_browser case={name} hosts={len(routes(doc))} routes=match")
        browser.close()


if __name__ == "__main__":
    verify()

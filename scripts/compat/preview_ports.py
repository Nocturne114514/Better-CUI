"""原版独立添加三路预览，对照 Rust 真实点击保存的合成图。
只在本机隔离服务中运行仓库示例。浏览器禁止提交和站外请求。
"""
import json
import os
import subprocess
import tempfile
from pathlib import Path

from playwright.sync_api import sync_playwright

from compare import BASE, ROOT, compare


def main():
    with tempfile.TemporaryDirectory(dir=ROOT / "target") as tmp, sync_playwright() as pw:
        env = {**os.environ, "BETTER_CUI_TEST_SERVER": BASE, "BETTER_CUI_OUTPUT_CASES": tmp}
        env.pop("BETTER_CUI_TEXT_WORKFLOWS", None)
        subprocess.run(["cargo", "test", "--release", "--locked", "runpath_real_offer_click_and_queue"],
                       cwd=ROOT, env=env, check=True)
        doc = json.loads((Path(tmp) / "previewed.json").read_text("utf8"))
        orig = json.loads((ROOT / "examples/preview-ports.json").read_text("utf8"))
        browser = pw.chromium.launch(channel="msedge", headless=True,
                                      args=["--disable-gpu", "--disable-background-networking"])
        page = browser.new_page()
        page.route("**/*", lambda r: r.continue_() if r.request.url.startswith(BASE + "/")
                   and "/prompt" not in r.request.url else r.abort())
        page.goto(BASE + "/", wait_until="domcontentloaded")
        page.wait_for_function("() => !!window.app?.canvas && !!LiteGraph?.registered_node_types?.MaskToImage")
        expected = page.evaluate("""async d=>{
            await app.loadGraphData(d,true,true)
            const g=app.graph
            const add=(from,kind)=>{
                const n=LiteGraph.createNode(kind)
                g.add(n)
                g.getNodeById(from).connect(0,n,0)
                return n.id
            }
            add(1,"PreviewAny")
            add(3,"PreviewImage")
            add(add(4,"MaskToImage"),"PreviewImage")
            return JSON.parse(JSON.stringify((await app.graphToPrompt()).output))
        }""",orig)
        api = compare(page, Path(tmp), "preview-ports", doc)
        assert api == expected, [key for key in set(api) | set(expected) if api.get(key) != expected.get(key)]
        assert api["8"]["inputs"]["images"] == ["7", 0]
        assert api["7"]["inputs"]["mask"] == ["4", 0]
        print("runpath_browser independent_wiring=match nodes=8 text=5 image=6 mask=7,8")
        browser.close()


if __name__ == "__main__":
    main()

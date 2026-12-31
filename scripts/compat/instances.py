"""本机隔离前端按实例打开同一子图，核对完整图和只运行单一路径的依赖。"""
import json
import subprocess
import tempfile
from pathlib import Path

from playwright.sync_api import sync_playwright

from compare import BASE, EXE, ROOT, compare


def verify():
    with sync_playwright() as pw, tempfile.TemporaryDirectory(dir=ROOT / "target") as td:
        browser = pw.chromium.launch(channel="msedge", headless=True,
                                     args=["--disable-gpu", "--disable-background-networking"])
        page = browser.new_page()
        page.route("**/*", lambda r: r.continue_() if r.request.url.startswith(BASE + "/")
                   and "/prompt" not in r.request.url else r.abort())
        page.goto(BASE + "/", wait_until="domcontentloaded")
        page.wait_for_function("() => !!window.app?.canvas && !!LiteGraph?.registered_node_types?.EmptyImage")
        source = ROOT / "examples/instances.json"
        doc = json.loads(source.read_text("utf8"))
        expected = compare(page, Path(td), "instances", doc)
        for host, origin in [(10, "5"), (11, "1")]:
            # 打开子图不会改变整个执行图。通过原版实际使用的实例对象进入，
            # 核实内部连线走的是该实例对应的上游。
            api = page.evaluate("""async ({doc, host}) => {
                await app.loadGraphData(doc,true,true)
                const n = app.graph.getNodeById(host)
                app.canvas.openSubgraph(n.subgraph,n)
                await new Promise(resolve => requestAnimationFrame(resolve))
                if (app.canvas.graph !== n.subgraph) throw new Error('instance not opened')
                return JSON.parse(JSON.stringify((await app.graphToPrompt()).output))
            }""", dict(doc=doc, host=host))
            assert api == expected
            for output, transform in [(6, 7), (9, 8)]:
                target = f"{host}:{output}"
                node = f"{host}:{transform}"
                assert api[target]["inputs"]["images"] == [node, 0]
                assert api[node]["inputs"]["image"] == [origin, 0]
                # 合成图的第一份实例接渐变链 1..5，第二份仅使用一张纯色输入。
                # 显式核对依赖集合，避免意外提交另一实例或同实例的另一条输出。
                needed = [target, node, *(["1","2","3","4","5"] if host == 10 else ["1"])]
                dest = Path(td) / f"output-{host}-{output}.json"
                subprocess.run([EXE, source, "--server", BASE, "--only-output", target,
                                "--export-api", dest], stdout=subprocess.DEVNULL, check=True)
                assert json.loads(dest.read_text("utf8")) == {k: api[k] for k in needed}
                print(f"instance={host} output={target} nodes={len(needed)} origin={origin} api=match")
        browser.close()


if __name__ == "__main__":
    verify()


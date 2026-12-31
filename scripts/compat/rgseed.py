"""核对原版保存、插件在入队前写入的两个种子副本及三个按钮。只用合成图，不提交任务。"""
import json
import tempfile
from pathlib import Path
from playwright.sync_api import sync_playwright
from compare import BASE, ROOT, compare


def main():
    doc = json.loads((ROOT / "examples/rgseed.json").read_text("utf8"))
    with sync_playwright() as pw, tempfile.TemporaryDirectory(dir=ROOT / "target") as td:
        browser = pw.chromium.launch(channel="msedge", headless=True,
                                     args=["--disable-gpu", "--disable-background-networking"])
        page = browser.new_page()
        page.route("**/*", lambda r: r.continue_() if r.request.url.startswith(BASE + "/") else r.abort())
        page.goto(BASE + "/", wait_until="domcontentloaded")
        page.wait_for_function("""() => Boolean(window.app?.graph &&
            window.LiteGraph?.registered_node_types?.['Seed (rgthree)'])""")
        compare(page, Path(td), "rgseed", doc)
        rows, buttons = page.evaluate("""async () => {
            const n=app.graph.getNodeById(1),rows=[],buttons=[];
            Object.assign(n.properties,{randomMin:41,randomMax:42});
            for (const cmd of [-1,-2,-2,-3,99,-1]) {
                n.seedWidget.value=cmd;
                const {workflow,output}=await app.graphToPrompt();
                n.handleApiHijacking({detail:{workflow,output}});
                rows.push([output[1].inputs.seed,workflow.nodes.find(v=>v.id==1).widgets_values[0],n.lastSeed]);
            }
            for (const idx of [2,1,3]) {
                n.widgets[idx].callback();
                buttons.push(n.seedWidget.value);
            }
            return [rows,buttons];
        }""")
        if rows != [[v]*3 for v in (41, 42, 43, 42, 99, 41)] or buttons != [41, -1, 41]:
            raise ValueError((rows, buttons))
        print("rgseed_prequeue api=workflow=last steps=6 buttons=3 match")
        browser.close()


if __name__ == "__main__":
    main()

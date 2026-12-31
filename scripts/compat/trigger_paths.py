"""在原版中重新打开跨子图 LoRA 夹具，只核对执行路径，不排队或向外部发出请求。

隔离后端有真实的 Manager 节点类和查询方法，但不含它的 Vue 控件。浏览器不能
代表该插件对隐藏属性的写回，所以这里只对照同一条执行路径和两端节点的类型。
"""
import json
import tempfile
from pathlib import Path

from playwright.sync_api import sync_playwright

from compare import BASE, ROOT, compile_graph


def route(api):
    loader, = [key for key, n in api.items() if n["class_type"] == "Lora Loader (LoraManager)"]
    toggle, = [key for key, n in api.items() if n["class_type"] == "TriggerWord Toggle (LoraManager)"]
    if loader.count(":") != 2 or toggle.count(":") != 1:
        raise AssertionError("需要双层加载器和单层触发词节点")
    if api[toggle]["inputs"].get("trigger_words") != [loader, 2]:
        raise AssertionError("跨图触发词输入不匹配")
    if api["7"]["inputs"]["text"] != [toggle, 0]:
        raise AssertionError("触发词输出没有接到根画布")
    return loader, toggle


def main():
    doc = json.loads((ROOT / "target/xlora-nested.json").read_text("utf8"))
    with tempfile.TemporaryDirectory(dir=ROOT / "target") as td, sync_playwright() as pw:
        native = compile_graph(doc, Path(td), "nested-triggers")
        loader, toggle = route(native)
        browser = pw.chromium.launch(channel="msedge", headless=True,
                                     args=["--disable-gpu", "--disable-background-networking"])
        page = browser.new_page(viewport={"width": 1440, "height": 900})
        page.route("**/*", lambda r: r.continue_() if r.request.url.startswith(BASE + "/") else r.abort())
        page.goto(BASE + "/", wait_until="domcontentloaded")
        page.wait_for_function("""() => Boolean(window.app?.graph && window.app?.graphToPrompt
            && window.LiteGraph?.registered_node_types?.['TriggerWord Toggle (LoraManager)'])""")
        for step in ("original", "reopened"):
            doc, output = page.evaluate("""async doc => {
                await window.app.loadGraphData(doc, true, true);
                const { workflow, output } = await window.app.graphToPrompt();
                return JSON.parse(JSON.stringify([workflow, output]));
            }""", doc)
            if route(output) != (loader, toggle):
                raise AssertionError("重开后实例路径变化")
            print(f"nested_browser={step} loader={loader} slot=2 toggle={toggle} sink=7 path=match")
        browser.close()


if __name__ == "__main__":
    main()

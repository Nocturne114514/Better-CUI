"""对比九类控件、开关改线和合成输出。只使用独立的本地测试服务。"""
from io import BytesIO
import json
from pathlib import Path
import tempfile
import time
from urllib.parse import urlencode
from urllib.request import urlopen

from PIL import Image
from playwright.sync_api import sync_playwright
from compare import BASE, ROOT, compare


def execute(api):
    # 避免改动示例后无意中将加载模型或调用模板的节点发往后端。
    allowed = {"SolidMask", "MaskComposite", "PrimitiveInt", "PrimitiveBoolean", "ImpactSwitch",
               "MaskToSEGS", "SegsToCombinedMask", "MaskToImage", "PreviewImage",
               "WeiLinPromptUIWithoutLora", "ShowText|pysssss"}
    if not all(n["class_type"] in allowed and not n["inputs"].get("auto_random") for n in api.values()):
        raise ValueError("未授权的测试节点")
    with urlopen(BASE + "/prompt", data=json.dumps({"prompt": api}).encode(), timeout=10) as r:
        key = json.load(r)["prompt_id"]
    for _ in range(100):
        with urlopen(BASE + "/history/" + key, timeout=10) as r:
            task = json.load(r).get(key)
        if task:
            return task["outputs"]
        time.sleep(0.1)
    raise TimeoutError("missing result")


def skip_id_hook(route):
    """0.0.72 重写 id 会卡住当前 LiteGraph 的第二个节点。只在提示词对照页省略该钩子。"""
    r = route.fetch()
    src = r.text()
    a = src.index("Object.defineProperty(this, 'id'")
    b = src.index("function onTisIdChange", a)
    route.fulfill(response=r, body=src[:a] + src[b:])


def open_page(browser, text=False):
    page = browser.new_page(locale="zh-CN")
    page.route("**/*", lambda r: r.continue_() if r.request.url.startswith(BASE + "/") else r.abort())
    if text:
        page.route(BASE + "/extensions/better_impact_fixture/weilin.js", skip_id_hook)
    page.goto(BASE + "/", wait_until="domcontentloaded")
    page.wait_for_function("""() => Boolean(window.app?.graph && app?.graphToPrompt
        && window.LiteGraph?.registered_node_types?.ImpactSwitch)""")
    # Impact 用堆栈中的 loadGraphData 判断加载和拖线，V8 默认只保留最近十层。
    page.evaluate("()=>{ Error.stackTraceLimit=100 }")
    return page


def main():
    with urlopen(BASE + "/object_info", timeout=20) as r:
        catalog = json.load(r)
    fresh = json.loads((ROOT / "target/im-defaults.json").read_text("utf8"))
    assert len(fresh) == 9
    for name in fresh:
        assert catalog[name]["python_module"] == "custom_nodes.better_impact_fixture"
    with sync_playwright() as pw, tempfile.TemporaryDirectory(dir=ROOT / "target") as td:
        browser = pw.chromium.launch(channel="msedge", headless=True,
                                     args=["--disable-gpu", "--disable-background-networking"])
        page = open_page(browser)
        for name in fresh:
            actual = page.evaluate("""t => {
                const n = LiteGraph.createNode(t)
                return [n.inputs.map(p => p.name), (n.widgets??[]).map(w => [w.name, w.value])]
            }""", name)
            assert actual == fresh[name], (name, actual)
        print("defaults=9 match")
        ports = page.evaluate("""()=>{
            app.graph.clear()
            const add=t=>{let n=LiteGraph.createNode(t); app.graph.add(n); return n}
            const n=add('ImpactSwitch'), a=add('SolidMask'), b=add('SolidMask'), c=add('SolidMask')
            const dump=()=>[n.inputs.map(i=>[i.name,i.type,i.link]),n.outputs[0].type,n.widgets[0].value]
            let result=[dump()]
            for(const m of [a,b,c]){
                m.connect(0,n,n.inputs.findIndex(i=>!i.link && i.name.startsWith("input")))
                result.push(dump())
            }
            n.widgets[0].value=3
            n.disconnectInput(3)
            result.push(dump())
            n.disconnectInput(0)
            result.push(dump())
            return result
        }""")
        assert ports == json.loads((ROOT / "target/im-ports.json").read_text("utf8")), ports
        print("switch states=6 match")
        folder = Path(td)
        doc = json.loads((ROOT / "examples/impact.json").read_text("utf8"))
        with urlopen(BASE + "/free", data=b'{"free_memory":true}', timeout=10):
            pass
        time.sleep(1)
        for branch in (1, 2):
            n = next(n for n in doc["nodes"] if n["id"] == 10)
            n["widgets_values"][0] = n["widgets_values_named"]["value"] = branch
            api = compare(page, folder, f"impact-{branch}", doc)
            assert api["5"]["inputs"]["select"] == ["10", 0]
            image, = execute(api)["6"]["images"]
            with urlopen(BASE + "/view?" + urlencode(image), timeout=10) as r:
                img = Image.open(BytesIO(r.read())).convert("RGB")
            assert img.size == (160, 96)
            assert img.tobytes() == (ROOT / f"target/im-{branch}.rgb").read_bytes()
            print(f"branch={branch} pixels=15360 changed=0")
        page.close()
        page = open_page(browser, text=True)
        doc = json.loads((ROOT / "examples/weilin.json").read_text("utf8"))
        api = compare(page, folder, "weilin", doc)
        assert execute(api)["3"]["text"] == ["morning light, misty forest"]
        print("weilin browser_id_hook=omitted text=match")
        browser.close()


if __name__ == "__main__":
    main()

"""在同一原版前端分别加载 API 和 Rust 恢复的画布，再比较执行图。
只使用合成示例。浏览器不能排队，CLI 读取本地目录快照。
"""
import json
from pathlib import Path
import subprocess
import tempfile
from urllib.request import urlopen
from playwright.sync_api import sync_playwright
from compare import BASE, ROOT, EXE


def original(page, api):
    # 走原版导入流程，包括子图编号改名、模板控件恢复、接线与自动排版。
    return page.evaluate("""async data => {
        await app.loadApiJson(data,"synthetic.json")
        const graph=app.graph.serialize()
        const {output}=await app.graphToPrompt()
        return JSON.parse(JSON.stringify({graph,output}))
    }""", api)


def check(page, tmp, tag, api):
    path = tmp / (tag + ".api.json")
    canvas = tmp / (tag + ".json")
    path.write_text(json.dumps(api, ensure_ascii=False), "utf8")
    before = path.read_bytes()

    def run(src, *args, ok=True):
        result = subprocess.run([EXE, src, "--catalog", tmp / "catalog.json", *args],
                                capture_output=True)
        assert (result.returncode == 0) == ok, (tag, result.stderr.decode("utf8", "replace")[-200:])

    ref = original(page, api)
    run(path, "--import-api", canvas)
    run(path, "--import-api", path, ok=False)
    assert before == path.read_bytes()
    doc = json.loads(canvas.read_text("utf8"))
    assert len(doc["nodes"]) == len(api)
    # 原版导入后可能将未接线的 widget 插槽折叠，不比较数组位置。
    def signature(g):
        names = {n["id"]: n for n in g["nodes"]}
        return sorted((str(a), o, str(b), names[b]["inputs"][i]["name"])
                      for _, a, o, b, i, *_ in g["links"])

    assert signature(ref["graph"]) == signature(doc), (tag, signature(ref["graph"]), signature(doc))
    # 浏览器与 Rust 的标题、控件及预览高度可以不同。按依赖列、列内位置和
    # 节点边缘之间的留白比较排版，避免只验证连线而放过相互遮挡的节点。
    def layout(g):
        columns = {}
        for node in g["nodes"]:
            x, y = node["pos"]
            columns.setdefault(x, []).append((y, str(node["id"]), node["size"]))
        previous = 0
        order = []
        for x, col in sorted(columns.items()):
            assert x - previous >= 99, (tag, x, previous)
            previous = x + max(w for _, _, (w, _) in col)
            bottom = 0
            for y, key, (_, height) in sorted(col):
                assert y - bottom >= 129, (tag, y, bottom)
                bottom = y + height
                order.append((len(order), key))
            order.append(None)
        return order

    assert layout(ref["graph"]) == layout(doc), (tag, layout(ref["graph"]), layout(doc))
    actual = page.evaluate("""async doc => {
        await app.loadGraphData(doc, true, true)
        return JSON.parse(JSON.stringify((await app.graphToPrompt()).output))
    }""", doc)
    for i, source in enumerate([canvas, path]):
        out = tmp / (tag + str(i) + ".round.json")
        run(source, "--export-api", out)
        rust = json.loads(out.read_text("utf8"))
        assert rust == actual == ref["output"], (tag, rust, actual, ref["output"])
    print(f"api_import_browser graph={tag} nodes={len(api)} links={len(doc['links'])} layout=match wiring=match reopen=match export=match source=unchanged", flush=True)


def main():
    with sync_playwright() as pw, tempfile.TemporaryDirectory(dir=ROOT / "target") as folder:
        tmp = Path(folder)
        with urlopen(BASE + "/object_info", timeout=20) as response:
            (tmp / "catalog.json").write_bytes(response.read())
        browser = pw.chromium.launch(channel="msedge", headless=True,
                                     args=["--disable-gpu", "--disable-background-networking"])
        page = browser.new_page()
        page.route("**/*", lambda r: r.continue_() if r.request.url.startswith(BASE + "/")
                   and "/prompt" not in r.request.url else r.abort())
        page.goto(BASE + "/", wait_until="domcontentloaded")
        page.wait_for_function("()=>!!window.app?.canvas && !!LiteGraph?.registered_node_types?.PrimitiveString")
        for tag in ["gradient", "subgraph", "preview-ports", "reroute-branches", "batch", "video"]:
            source = json.loads((ROOT / f"examples/{tag}.json").read_text("utf8"))
            api = page.evaluate("""async doc => {
                await app.loadGraphData(doc,true,true)
                return JSON.parse(JSON.stringify((await app.graphToPrompt()).output))
            }""", source)
            check(page, tmp, tag, api)
        value = {"class_type": "PrimitiveStringMultiline", "inputs": {"value": "云朵\n海面"},
                 "_meta": {"title": "合成文本"}}
        collision = {"2:6": value, "2_6": value, "2_6_": value,
                     "7": {"class_type": "PreviewAny", "inputs": {"source": ["2:6", 0]},
                           "_meta": {"title": "预览"}}}
        check(page, tmp, "collision", collision)
        check(page, tmp, "empty", {})
        browser.close()


if __name__ == "__main__":
    main()

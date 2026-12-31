"""局部选区的 Ctrl+Shift+V。原版读写器只接收本地合成图，不访问系统剪贴板。"""
import json
import os
import subprocess
import tempfile
from pathlib import Path

from playwright.sync_api import sync_playwright
from compare import BASE, ROOT

CASES = [
    ("gradient", [5, 6], []),
    ("reroutes", [5], []),
    ("reroutes", [5], [2]),
    ("reroutes", [5], [1, 2]),
    ("states", [7, 6], []),
    ("routed-subgraph", [7], []),
]

# 对比同一次序列化前后的拓扑。记录原始输入端口，避免只比连线总数漏掉接错上游。
PASTE = """async ({doc, ids, points, html}) => {
    await app.loadGraphData(doc,true,true)
    const graph=app.canvas.graph
    const items=ids.map(id=>graph.getNodeById(id)).concat(points.map(id=>graph.reroutes.get(id)))
    const data=html ? JSON.parse(new TextDecoder().decode(Uint8Array.from(
        atob(html.match(/data-comfy-metadata="([^"]+)"/)[1]),c=>c.charCodeAt(0)
    ))) : app.canvas._serializeItems(items)
    const copy=x=>JSON.parse(JSON.stringify(x))
    const before=copy((await app.graphToPrompt()).workflow)
    app.canvas._deserializeItems(copy(data),{connectInputs:true,position:[1040,460]})
    return {data,before,after:copy((await app.graphToPrompt()).workflow)}
}"""


def topology(graph):
    def xy(item):
        return tuple(round(v, 2) for v in item["pos"])

    # 子图副本可以拥有不同的定义编号，按实例在画布中的位置及节点序号归一化。
    defs = {s["id"] for s in (graph.get("definitions") or {}).get("subgraphs", [])}
    ids = {n["id"]: i for i, n in enumerate(graph["nodes"])}
    nodes = [("subgraph" if n["type"] in defs else n["type"], xy(n)) for n in graph["nodes"]]
    extra = graph.get("extra") or {}
    ext = {e["id"]: e for e in extra.get("linkExtensions", [])}
    points = {p["id"]: p for p in graph.get("reroutes") or extra.get("reroutes", [])}
    edges = []
    for link in graph["links"]:
        if isinstance(link, list):
            lid, src, output, dst, slot, _ = link
            parent = ext.get(lid, {}).get("parentId")
        else:
            src, output = link["origin_id"], link["origin_slot"]
            dst, slot = link["target_id"], link["target_slot"]
            parent = link.get("parentId")
        path = []
        while parent is not None:
            assert len(path) < len(points)
            path.append(xy(points[parent]))
            parent = points[parent].get("parentId")
        edges.append((ids[src], output, ids[dst], slot, path))
    return nodes, sorted(edges), sorted(map(xy, points.values()))


def verify():
    with sync_playwright() as pw, tempfile.TemporaryDirectory(dir=ROOT / "target") as td:
        browser = pw.chromium.launch(channel="msedge", headless=True,
                                     args=["--disable-gpu", "--disable-background-networking"])
        page = browser.new_page()
        page.route("**/*", lambda r: r.continue_() if r.request.url.startswith(BASE + "/")
                   and "/prompt" not in r.request.url else r.abort())
        page.goto(BASE + "/", wait_until="domcontentloaded")
        page.wait_for_function("() => !!window.app?.canvas && !!LiteGraph?.registered_node_types?.EmptyImage")
        cases = []
        for i, (name, ids, points) in enumerate(CASES):
            doc = json.loads((ROOT / f"examples/{name}.json").read_text("utf8"))
            args = dict(doc=doc, ids=ids, points=points)
            case = page.evaluate(PASTE, args)
            path = Path(td) / f"{i}.case"
            path.write_text(json.dumps(dict(case, ids=ids, points=points)), "utf8")
            cases.append((path, args, topology(case["after"])))
        command = ["cargo", "test", "--locked", "--release", "clipboard_connected_browser"]
        subprocess.run(command, check=True, cwd=ROOT, env={**os.environ, "BETTER_CUI_LINK_CLIP_DIR": td})
        for path, args, expected in cases:
            for ext in [".rust", ".browser", ".html"]:
                raw = path.with_suffix(ext).read_text("utf8")
                doc = page.evaluate(PASTE, dict(args, html=raw))["after"] if ext == ".html" else json.loads(raw)
                actual = topology(doc)
                assert actual == expected, (path.name, ext, actual, expected)
            print("connected_paste", path.stem, "nodes", len(expected[0]), "links", len(expected[1]),
                  "points", len(expected[2]), "matches=3")
        browser.close()


if __name__ == "__main__":
    verify()


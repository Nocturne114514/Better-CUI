"""以原版 LiteGraph 画布对照 Alt 复制。只使用仓库示例和本机隔离端口。"""
import json
import os
import subprocess
import tempfile
import time
from io import BytesIO
from pathlib import Path
from urllib.parse import urlencode
from urllib.request import urlopen

from PIL import Image

from playwright.sync_api import sync_playwright

from compare import BASE, EXE, ROOT, compare
from floating import signature as floating_signature


def drag(page, mode):
    fixture = {"graph": "routed-subgraph", "floating": "floating"}.get(mode, "gradient")
    original = json.loads((ROOT / "examples" / f"{fixture}.json").read_text("utf8"))
    page.evaluate("""async ([doc,mode]) => {
        await app.loadGraphData(doc,true,true)
        const c=app.canvas
        c.ds.scale=mode==="zoom" ? 0.5 : 1
        c.ds.offset[0]=200
        c.ds.offset[1]=240
        c.setDirty(true,true)
        c.deselectAll()
        if(mode==="select") c.selectNodes(app.graph._nodes.slice(0,3))
        if(mode==="pin") app.graph.getNodeById(1).pin(true)
    }""", [original, mode])
    page.wait_for_timeout(400)
    # 必须经过浏览器的真实鼠标事件，直接调用 cloneNodes 会跳过固定、选择和组合键逻辑。
    x, y = {"graph": (754, 515), "zoom": (137.5, 112.5)}.get(mode, (275, 225))
    page.mouse.move(x, y)
    if mode == "ctrl":
        page.keyboard.down("Control")
    page.keyboard.down("Alt")
    page.mouse.down()
    if mode == "early":
        page.keyboard.up("Alt")
    if mode != "click":
        page.mouse.move(x + 45, y + 30, steps=5)
    page.mouse.up()
    page.keyboard.up("Alt")
    if mode == "ctrl":
        page.keyboard.up("Control")
    page.wait_for_timeout(250)
    return page.evaluate("""mode => {
        const g=app.graph, c=app.canvas
        const src=g.getNodeById(mode==="graph" ? 7 : 1)
        const node=mode==="ctrl" ? src : g._nodes.at(-1)
        return {count:g._nodes.length, original:[...src.pos], pos:[...node.pos],
                pinned:!!node.flags.pinned, distinct:src.type!==node.type,
                selected:c.selectedItems.size===1 && c.selectedItems.has(node),
                inputs:node.inputs.filter(i=>i.link!=null).length,
                outputs:node.outputs.reduce((n,o)=>n+(o.links?.length??0),0),
                floating:g.floatingLinks.size, points:g.reroutes.size}
    }""", mode)


def signature(doc, mode):
    nodes = doc["nodes"]
    src = nodes[4 if mode == "graph" else 0]
    node = src if mode == "ctrl" else nodes[-1]
    table = doc if "reroutes" in doc else doc.get("extra", {})
    # Rust 测试已在指针松开后校验副本选区，选区本身不写入工作流。
    return dict(count=len(nodes), original=src["pos"], pos=node["pos"],
                pinned=node.get("flags", {}).get("pinned", False),
                distinct=src["type"] != node["type"], selected=True,
                inputs=sum(p.get("link") is not None for p in node.get("inputs", [])),
                outputs=sum(len(p.get("links") or []) for p in node.get("outputs", [])),
                floating=len(doc.get("floatingLinks", table.get("floatingLinks", []))), points=len(table.get("reroutes", [])))


def render(api):
    """只执行两份内置合成图。用像素验证无上游的闲置副本不影响原来的输出。"""
    allowed = {"EmptyImage", "SolidMask", "ImageCompositeMasked", "FeatherMask", "PreviewImage"}
    if len(api) not in (6, 8) or {n["class_type"] for n in api.values()} != allowed:
        raise ValueError("只接受示例中的渐变合成图")
    with urlopen(BASE + "/prompt", data=json.dumps({"prompt": api}).encode(), timeout=10) as res:
        uid = json.load(res)["prompt_id"]
    deadline = time.monotonic() + 45
    while time.monotonic() < deadline:
        with urlopen(BASE + "/history/" + uid, timeout=10) as res:
            item = json.load(res).get(uid)
        if not item:
            time.sleep(.1)
            continue
        assert item["status"]["status_str"] == "success"
        info, = item["outputs"]["6"]["images"]
        with urlopen(BASE + "/view?" + urlencode(info), timeout=10) as res:
            rgb = Image.open(BytesIO(res.read())).convert("RGB")
            assert rgb.size == (768, 512)
            return rgb.tobytes()
    raise TimeoutError("隔离服务没有返回合成图")


def floating_roundtrip(page, folder, doc):
    """悬空示例刻意断开了通往预览的 source。复制不能悄悄修复或绕过它。"""
    original = json.loads((ROOT / "examples/floating.json").read_text("utf8"))
    saved, connected = page.evaluate("""async d=>{
        await app.loadGraphData(d,true,true)
        const saved = JSON.parse(JSON.stringify(app.graph.serialize()))
        await app.loadGraphData(saved,true,true)
        const g=app.graph
        g.getNodeById(2).connect(0,g.getNodeById(5),1)
        return [saved, JSON.parse(JSON.stringify(g.serialize()))]
    }""", doc)
    assert floating_signature(original) == floating_signature(doc) == floating_signature(saved)
    for i, workflow in enumerate([original, doc, saved]):
        path = folder / f"pending-{i}.json"
        path.write_text(json.dumps(workflow), "utf8")
        result = subprocess.run([EXE, path, "--check", "--server", BASE], capture_output=True)
        message = result.stdout + result.stderr
        assert result.returncode != 0 and b"#5 ImageCompositeMasked" in message and b"source" in message
    print("clone_pending tips=2 points=3 topology=match rejected=source")
    compare(page, folder, "clone-floating-connected", connected)


def main():
    with sync_playwright() as pw, tempfile.TemporaryDirectory(dir=ROOT / "target") as tmp:
        folder = Path(tmp)
        env = {**os.environ, "BETTER_CUI_CLONE_CASES": tmp}
        subprocess.run(["cargo", "test", "--locked", "--release", "--features", "metrics",
                        "alt_clone_pointer_matrix"], cwd=ROOT, env=env, check=True)
        browser = pw.chromium.launch(channel="msedge", headless=True,
                                     args=["--disable-gpu", "--disable-background-networking"])
        page = browser.new_page(viewport={"width": 1440, "height": 900})
        page.route("**/*", lambda r: r.continue_() if r.request.url.startswith(BASE + "/")
                   and "/prompt" not in r.request.url else r.abort())
        page.goto(BASE + "/", wait_until="domcontentloaded")
        page.wait_for_function("""() => !!window.app?.canvas &&
            !!window.LiteGraph?.registered_node_types?.EmptyImage""")
        for mode in ("drag", "click", "select", "pin", "early", "ctrl", "graph", "floating", "zoom"):
            doc = json.loads((folder / f"{mode}.json").read_text("utf8"))
            expected, actual = drag(page, mode), signature(doc, mode)
            assert expected == actual, (mode, expected, actual)
            print(f"alt_clone {mode} pos={actual['pos']} nodes={actual['count']} match")
            if mode == "floating":
                floating_roundtrip(page, folder, doc)
            if mode in ("drag", "graph"):
                api = compare(page, folder, "clone-" + mode, doc)
                if mode == "graph":
                    original = json.loads((ROOT / "examples/routed-subgraph.json").read_text("utf8"))
                    before = compare(page, folder, "clone-original", original)
                    assert len(api) == 8 and len(before) == 6
                    assert render(before) == render(api)
                    print("clone_execution original=6 duplicated=8 rgb_pixels=393216 changed=0")
        browser.close()


if __name__ == "__main__":
    main()

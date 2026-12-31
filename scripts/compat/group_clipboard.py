"""通过隔离原版浏览器和 Rust 的双向 HTML 粘贴核对分组框。

只用内存中的 ClipboardEvent 和合成画布，不访问系统剪贴板、用户文件或队列。
运行前按 docs/clipboard.md 启动项目的本地测试服务。
"""
import json
import os
import subprocess
import tempfile
from pathlib import Path

from playwright.sync_api import sync_playwright

from compare import BASE, ROOT

# 在同一幅嵌套图上选择框，再粘贴到已有节点旁。LiteGraph 可能按面积重排框，
# 以 ID 区分原件和副本，跨文档只比较非 ID 属性。
SCENE = """async ({indices, pinned, html, boxes}) => {
    const g = app.graph, c = app.canvas
    c.deselectAll()
    g.clear()
    const frames = (boxes || [[203,113,600,540],[241,185,470,414],[-201,52,265,108]]).map((b,i)=>{
        const group = new LiteGraph.LGraphGroup(boxes ? "框 " + i : ["外框", "内框", "空框"][i])
        g.add(group)
        group.setBounds(...b)
        if (pinned.includes(i)) group.pin(true)
        return group
    })
    const n = LiteGraph.createNode("StringConcatenate")
    g.add(n)
    n.pos = [281,301]
    n.size = [200,150]
    c.draw(true,true)
    const selected = indices.map(i=>frames[i])
    c.selectItems(selected)
    const transfer = new DataTransfer()
    const send = name => document.dispatchEvent(new ClipboardEvent(name,
        {clipboardData:transfer, cancelable:true, bubbles:true}))
    if (html) transfer.setData("text/html",html)
    else send("copy")
    c.graph_mouse[0] = 50
    c.graph_mouse[1] = 100
    send("paste")
    await new Promise(r=>requestAnimationFrame(r))
    const added = g._groups.filter(v=>!frames.includes(v))
    const result = {
        html:transfer.getData("text/html"),
        selected:selected.map(v=>v.serialize()),
        groups:added.map(v=>v.serialize()),
        active:added.every(v=>c.selectedItems.has(v)) && c.selectedItems.size===added.length,
        unique:new Set(g._groups.map(v=>v.id)).size===g._groups.length
    }
    c.deleteSelected()
    result.restored = g._groups.length===frames.length && frames.every(v=>g._groups.includes(v))
        && g._nodes.length===1 && g._nodes[0]===n && n.pos[0]===281 && n.pos[1]===301
    return JSON.parse(JSON.stringify(result))
}"""


def verify():
    cases = [dict(indices=ids, pinned=pins) for ids, pins in [
        ([0], []), ([1], [1]), ([2], []), ([0, 1], [0]), ([2, 1, 0], [1]), ([2, 0], [0, 2])
    ]]
    # 可选的本地覆盖只取每张画布的框位置、尺寸和固定状态，框标题重新生成。
    # 不向浏览器传输文件名、提示词、节点、媒体或原版插件字段。
    directory = os.environ.get("BETTER_CUI_TEXT_WORKFLOWS")
    if directory:
        for path in sorted(Path(directory).glob("*.json")):
            doc = json.loads(path.read_bytes())
            for graph in [doc, *doc.get("definitions", {}).get("subgraphs", [])]:
                groups = graph.get("groups") or []
                if groups:
                    cases.append(dict(indices=list(range(len(groups))),
                                      boxes=[g["bounding"][:4] for g in groups],
                                      pinned=[i for i, g in enumerate(groups) if (g.get("flags") or {}).get("pinned")]))
    with tempfile.TemporaryDirectory() as td, sync_playwright() as pw:
        folder = Path(td)
        browser = pw.chromium.launch(channel="msedge", headless=True,
                                     args=["--disable-gpu", "--disable-background-networking"])
        page = browser.new_page()
        page.route("**/*", lambda r: r.continue_() if r.request.url.startswith(BASE + "/")
                   and "/prompt" not in r.request.url else r.abort())
        page.goto(BASE + "/", wait_until="domcontentloaded")
        page.wait_for_function("()=>!!window.app?.canvas && !!window.LiteGraph?.registered_node_types?.StringConcatenate")
        page.wait_for_timeout(800)
        original = [page.evaluate(SCENE, case) for case in cases]
        assert all("data-comfy-metadata" in row["html"] for row in original)
        (folder / "browser.json").write_text(json.dumps(original), "utf8")
        # 可复用刚运行过的 release 测试二进制，避免再次编译整个窗口程序。
        binary = os.environ.get("BETTER_CUI_TEST_EXE")
        cmd = [binary, "clipboard_group_browser"] if binary else [
            "cargo", "test", "--release", "--locked", "--features", "metrics", "clipboard_group_browser"]
        subprocess.run(cmd, cwd=ROOT, check=True, env={**os.environ, "BETTER_CUI_GROUP_CASES": td})
        native = json.loads((folder / "native.json").read_text("utf8"))

        def canonical(groups):
            return sorted([{k: v for k, v in g.items() if k != "id"} for g in groups],
                          key=lambda g: g["title"])

        for case, source, rust in zip(cases, original, native, strict=True):
            repaste = page.evaluate(SCENE, {**case, "html": rust["html"]})
            for row in (source, repaste):
                assert row["active"] and row["restored"] and row["unique"], case
                assert len(row["groups"]) == len(case["indices"]), case
                for actual, expected in zip(canonical(row["groups"]), canonical(rust["groups"]), strict=True):
                    # 浏览器用 Float32Array 保存几何信息，JSON 可能输出对应的双精度十进制数。
                    bounds = zip(actual.pop("bounding"), expected.pop("bounding"), strict=True)
                    error = max(abs(x-y) for x, y in bounds)
                    assert error < 0.01 and actual == expected, (error, actual, expected)
        browser.close()
        print(f"PASS cases={len(cases)} groups={sum(len(c['indices']) for c in cases)} "
              "browser_to_rust=match rust_to_browser=match selection=match delete=match")


if __name__ == "__main__":
    verify()

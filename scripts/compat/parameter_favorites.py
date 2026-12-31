"""隔离的原版 Edge → Rust → 新 Edge 收藏往返。只处理仓库合成图，不入队。"""
import json
import os
from pathlib import Path
import subprocess
import tempfile

from compare import BASE, ROOT, compile_graph, sync_playwright


def favorites(browser, doc, create=False):
    # 新上下文不会沿用上一次加载的工作流路径及 Pinia 状态。直接导入当前
    # 网页已加载模块公开的 store，使用原版的定位、序列化与反序列化实现。
    page = browser.new_page()
    page.route("**/*", lambda r: r.continue_() if r.request.url.startswith(BASE + "/")
               and "/prompt" not in r.request.url else r.abort())
    page.goto(BASE + "/", wait_until="domcontentloaded")
    page.wait_for_function("()=>!!window.app?.canvas && !!LiteGraph?.registered_node_types?.EmptyImage")
    result = page.evaluate(r"""async ([doc,create])=>{
        await app.loadGraphData(doc,true,true)
        const url=performance.getEntriesByType("resource").map(r=>r.name)
            .find(n=>n.startsWith(location.origin+"/assets/app-") && n.endsWith(".js"))
        const source=await (await fetch(url)).text()
        const name=source.match(/var (\w+)=\w+\(.favoritedWidgets.,\(\)=>/)[1]
        const alias=source.match(new RegExp("\\b"+name+" as (\\w+)\\b"))[1]
        const store=(await import(url))[alias]()
        if(create){
            const root=app.rootGraph
            const inner=root.getNodeById(2).subgraph.getNodeById(6)
            store.addFavorite(root.getNodeById(1),"width")
            store.addFavorite(inner,"height")
            store.addFavorite(root.getNodeById(1),"height")
            store.addFavorite(inner,"upscale_method")
        }
        const rows=store.validFavoritedWidgets.map(w=>[w.nodeLocatorId,w.widgetName,w.widget.value])
        const {workflow,output}=await app.graphToPrompt()
        // 经由真实 JSON 序列化，省略原版对象上的 undefined 属性。
        // Playwright 直接传对象会把它们改成 null，造成 LiteGraph 读图失败。
        return {rows,workflow:JSON.stringify(workflow),output}
    }""", [doc, create])
    page.close()
    return result


def main():
    sample = json.loads((ROOT / "examples/subgraph.json").read_text("utf8"))
    inner = sample["definitions"]["subgraphs"][0]["id"] + ":6"
    with sync_playwright() as pw, tempfile.TemporaryDirectory(prefix="favorites-") as tmp:
        browser = pw.chromium.launch(channel="msedge", headless=True,
                                     args=["--disable-gpu", "--disable-background-networking"])
        first = favorites(browser, sample, True)
        assert first["rows"] == [["1", "width", 512], [inner, "height", 256],
                                 ["1", "height", 320], [inner, "upscale_method", "bilinear"]]
        folder = Path(tmp)
        (folder / "browser.json").write_text(first["workflow"], "utf8")
        binary = os.getenv("BETTER_CUI_FAVORITE_TEST_EXE")
        command = [binary] if binary else ["cargo", "test", "--release", "--locked", "--offline",
                                           "--features", "metrics", "--"]
        subprocess.run([*command, "favorite_browser_bridge", "--ignored", "--nocapture",
                        "--test-threads=1"], cwd=ROOT, check=True,
                       env=dict(os.environ, BETTER_CUI_FAVORITE_BRIDGE=tmp))
        edited = json.loads((folder / "rust.json").read_text("utf8"))
        after = favorites(browser, edited)
        assert after["rows"] == [[inner, "upscale_method", "bilinear"], ["1", "width", 512],
                                 [inner, "height", 384], ["1", "batch_size", 1]], after["rows"]
        assert after["output"]["2:6"]["inputs"]["height"] == 384
        assert after["output"]["1"]["inputs"]["height"] == 320
        # 两份文档分别交给桌面端和原版生成执行图，跳过受本地语言影响的标题。
        for tag, doc, expected in [("before", json.loads(first["workflow"]), first["output"]),
                                   ("after", edited, after["output"])]:
            actual = compile_graph(doc, folder, tag)
            assert len(expected) == 4 and actual.keys() == expected.keys()
            for node in expected:
                for field in ("class_type", "inputs"):
                    assert actual[node][field] == expected[node][field], (tag, node, field)
        browser.close()
        print("Edge → Rust → Edge favorites=4 order=match api_graphs=2 api_nodes=8 root_height=320 inner_height=384 submitted=0")


if __name__ == "__main__":
    main()

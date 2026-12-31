"""用本地浏览器的真实复制、粘贴处理器走两个方向。
全程使用合成文件及内存 DataTransfer，不访问系统剪贴板，不提交工作流。
"""
import argparse
import json
import os
import subprocess
import tempfile
from pathlib import Path

from playwright.sync_api import sync_playwright

from compare import BASE, ROOT, compile_graph

CASES = ["gradient", "subgraph", "reroutes", "routed-subgraph", "states"]


def canonical(api):
    # 复制子图时实例和内部 ID 按目标画布重新分配。按节点排列重建规范编号，
    # 同时比较每个输入的具体上游及端口，不能只比较节点类的集合。
    ids = {name: i for i, name in enumerate(api)}
    result = []
    for node in api.values():
        entry = dict(node)
        inputs = dict(node["inputs"])
        for k, v in inputs.items():
            if isinstance(v, list) and len(v) == 2 and isinstance(v[0], str) and isinstance(v[1], int):
                inputs[k] = [ids[v[0]], v[1]]
        entry["inputs"] = inputs
        result.append(entry)
    return result


def layout(doc):
    def one(g):
        reroutes = g.get("reroutes") or (g.get("extra") or {}).get("reroutes") or []
        # 在相同鼠标位置核对实际坐标及全部相对偏移。
        x, y = g["nodes"][0]["pos"]
        def relative(p):
            return round(p[0] - x, 2), round(p[1] - y, 2)
        return ((round(x,2),round(y,2)),[relative(n["pos"]) for n in g["nodes"]],
                sorted(relative(r["pos"]) for r in reroutes),
                [(b.get("title"), relative(b["bounding"])) for b in (g.get("groups") or [])],
                len(g["links"]))
    return [one(g) for g in [doc, *(doc.get("definitions") or {}).get("subgraphs", [])]]


def paste(page, html):
    # 与 Rust 测试共用落点。固定组留在原坐标，不能只比较原文件保存位置。
    return page.evaluate("""async html=>{
        await app.loadGraphData({nodes:[],links:[],groups:[],version:0.4,config:{},extra:{},
            last_node_id:0,last_link_id:0},true,true)
        app.canvas.graph_mouse[0]=50
        app.canvas.graph_mouse[1]=100
        const transfer=new DataTransfer()
        transfer.setData("text/html",html)
        document.dispatchEvent(new ClipboardEvent('paste',{clipboardData:transfer,cancelable:true,bubbles:true}))
        await new Promise(r=>requestAnimationFrame(r))
        return JSON.parse(JSON.stringify(await app.graphToPrompt()))
    }""", html)


def verify(mixed=False):
    with sync_playwright() as pw, tempfile.TemporaryDirectory() as td:
        folder = Path(td)
        browser = pw.chromium.launch(channel="msedge", headless=True,
                                     args=["--disable-gpu", "--disable-background-networking"])
        page = browser.new_page()
        page.route("**/*", lambda r: r.continue_() if r.request.url.startswith(BASE + "/")
                   and "/prompt" not in r.request.url else r.abort())
        page.goto(BASE + "/", wait_until="domcontentloaded")
        page.wait_for_function("() => !!window.app?.canvas && !!LiteGraph?.registered_node_types?.EmptyImage")
        original = {}
        for k in CASES:
            doc = json.loads((ROOT / f"examples/{k}.json").read_text("utf8"))
            # 所有节点与连线仍参与执行。混合模式额外选中两个不相邻的框，
            # 验证全选节点没有顺带复制其他分组，也未丢失分线点和子图定义。
            data = page.evaluate("""async ([doc,mixed])=>{
                await app.loadGraphData(doc,true,true)
                const {workflow,output}=await app.graphToPrompt()
                app.canvas.selectItems()
                if(mixed){
                    const items=[...app.canvas.selectedItems].filter(v=>!app.graph._groups.includes(v))
                    app.canvas.deselectAll()
                    for(const [i,box] of [[-80,30,800,490],[10,70,400,320],[840,186,310,215]].entries()){
                        const group = new LiteGraph.LGraphGroup("Frame "+i)
                        app.graph.add(group)
                        group.setBounds(...box)
                        if(i!==1) items.push(group)
                    }
                    app.canvas.selectItems(items)
                }
                const transfer=new DataTransfer()
                document.dispatchEvent(new ClipboardEvent('copy',{clipboardData:transfer,cancelable:true,bubbles:true}))
                return {html:transfer.getData("text/html"),workflow,output}
            }""", [doc,mixed])
            assert "data-comfy-metadata=" in data["html"]
            (folder / f"clip-{k}.html").write_text(data.pop("html"), "utf8")
            original[k] = data
        binary = os.environ.get("BETTER_CUI_TEST_EXE")
        cmd = ([binary, "clipboard_browser_payloads", "--nocapture"] if binary else
               ["cargo", "test", "--release", "--locked", "clipboard_browser_payloads", "--", "--nocapture"])
        subprocess.run(cmd, cwd=ROOT, check=True,
                       env={**os.environ, "BETTER_CUI_CLIP_CASES": td})
        for k in CASES:
            html = (folder / f"clip-{k}.out.html").read_text("utf8")
            native = paste(page, (folder / f"clip-{k}.html").read_text("utf8"))
            result = paste(page, html)
            rust_doc = json.loads((folder / f"clip-{k}.json").read_text("utf8"))
            for tag, doc in [("rust", rust_doc), ("repaste", result["workflow"])]:
                if mixed:
                    assert sorted(g["title"] for g in doc["groups"]) == ["Frame 0", "Frame 2"], (k, tag, "groups")
                api = compile_graph(doc, folder, k + "-" + tag)
                expected = original[k]["output"]
                # JS 的整数键遍历先于带实例前缀的键。Rust 保持图顺序，按同一规则还原。
                def ordered(values):
                    return {i: values[i] for i in sorted(values, key=lambda s: [int(p) for p in s.split(":")])}
                assert canonical(ordered(api)) == canonical(ordered(expected)), (k, tag, "api")
                # 再次粘贴发生在包含固定组的目标图结构上。直接从 Rust 文件重开
                # 并由原版重新复制一份，与第二次粘贴做同阶段参考比较。
                if tag == "rust":
                    assert layout(doc) == layout(native["workflow"]), (k, tag, "layout")
                    reference = page.evaluate("""async d=>{
                        await app.loadGraphData(d,true,true)
                        app.canvas.selectItems()
                        const t=new DataTransfer()
                        document.dispatchEvent(new ClipboardEvent("copy",{clipboardData:t,cancelable:true,bubbles:true}))
                        return t.getData("text/html")
                    }""",doc)
                    second = paste(page, reference)
                else:
                    assert layout(doc) == layout(second["workflow"]), (k, tag, "layout")
            assert canonical(ordered(result["output"])) == canonical(ordered(expected)), (k, "original")
            print(f"clipboard_exchange case={k} nodes={len(rust_doc['nodes'])} "
                  "api=match layout=match browser_repaste=match")
        browser.close()


if __name__ == "__main__":
    parser = argparse.ArgumentParser()
    parser.add_argument("--mixed", action="store_true", help="全选节点并仅复制两个指定分组")
    verify(parser.parse_args().mixed)


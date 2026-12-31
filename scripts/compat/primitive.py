"""原版 Comfy.WidgetInputs 与 Rust 双向回读。浏览器只载入本机隔离示例，
仅对内置 SolidMask 合成图做 CPU 执行比较，不上传本机工作流和素材。
"""
import json
import os
import subprocess
import tempfile
from pathlib import Path
from playwright.sync_api import sync_playwright
from compare import BASE, ROOT, compile_graph
from numeric_widgets import render_gradient


def reference(page):
    # 直接调用原版输入端口双击处理器。端口由 LiteGraph 分配，不手写 Primitive 布局。
    return page.evaluate("""async ([sample,scaled])=>{
        const rows=[]
        const snap=()=>JSON.parse(JSON.stringify(app.graph.serialize()))
        for(const [cls,field,value,policy] of [
            ['EmptyImage','width',421,'increment'],
            ['SolidMask','value',0.42,'increment'],
            ['ImageCompositeMasked','resize_source',true,null],
            ['ImageScaleBy','upscale_method','area','decrement'],
            ['PrimitiveStringMultiline','value','sample text',null],
            ['KSampler','seed',29,'increment']
        ]){
            await app.loadGraphData(structuredClone(cls==='ImageScaleBy'?scaled:sample),true,true)
            function add(k){const n=LiteGraph.createNode(k);app.graph.add(n);return n}
            const n=app.graph.nodes.find(n=>n.type===cls)??add(cls)
            if(cls==='KSampler'){
                // 只比较 API。不提交模型任务。
                const ckpt=add('CheckpointLoaderSimple'),encode=add('CLIPTextEncode')
                ckpt.widgets[0].value='primitive-test.safetensors'
                ckpt.connect(0,n,0);ckpt.connect(1,encode,0)
                encode.connect(0,n,1);encode.connect(0,n,2)
                add('EmptyLatentImage').connect(0,n,3)
                n.widgets[1].value='fixed'
            }
            const ix=n.inputs.findIndex(p=>p.name===field),doc=snap()
            if(ix<0)throw Error('missing '+field)
            // 序列化可省略未接线的插槽。测试把原版内存中的真实插槽带给 Rust。
            const target=doc.nodes.find(a=>String(a.id)===String(n.id))
            if(!target.inputs?.some(p=>p.name===field)){
                target.inputs=n.inputs.map(p=>({name:p.name,type:p.type,link:p.link??null,
                    ...(p.widget?{widget:{name:p.widget.name}}:{})}))
            }
            n.onInputDblClick(ix)
            const p=app.graph.nodes.find(x=>x.type==='PrimitiveNode')
            const primitive=()=>snap().nodes.find(x=>x.type==='PrimitiveNode')
            const initial=primitive()
            p.widgets[0].value=value;p.widgets[0].callback?.(value)
            if(policy)p.widgets[1].value=policy
            const browser=snap()
            const api=JSON.parse(JSON.stringify((await app.graphToPrompt()).output))
            if(policy)await p.widgets[1].afterQueued()
            rows.push({doc,id:n.id,field,value,policy,browser,initial,api,next:primitive()})
        }
        return rows
    }""", [json.loads((ROOT / "examples" / name).read_text("utf8"))
            for name in ("gradient.json", "choices.json")])


def shape(n):
    return {key: n.get(key) for key in ("type", "title", "widgets_values", "widgets_values_named", "outputs")}


def compare(page, row, result):
    field = row["field"]
    for name, key in [("initial", "initial"), ("next", "next"), ("next", "original_next")]:
        a, b = shape(row[name]), shape(result[key])
        assert a == b, (field, key, a, b)
    assert row["api"] == result["api"], (field, "api")
    def values(d):
        return {str(n["id"]): n.get("widgets_values") for n in d["nodes"]}
    assert values(row["browser"]) == values(result["doc"]), (field, "propagation")
    back = page.evaluate("""async d=>{
        await app.loadGraphData(d,true,true)
        const snapshot=app.graph.serialize()
        return JSON.parse(JSON.stringify({doc:snapshot,api:(await app.graphToPrompt()).output}))
    }""", result["doc"])
    assert values(back["doc"]) == values(row["browser"]), (field, "reopen")
    assert back["api"] == row["api"], (field, "api after reopen")
    print("primitive_browser", field, "initial=match target=match api=match reopen=match advance=match")


def main():
    with sync_playwright() as pw, tempfile.TemporaryDirectory(dir=ROOT / "target") as folder:
        browser = pw.chromium.launch(channel="msedge", headless=True,
                                    args=["--disable-gpu", "--disable-background-networking"])
        page = browser.new_page()
        page.route("**/*", lambda r: r.continue_() if r.request.url.startswith(BASE + "/")
                   and "/prompt" not in r.request.url else r.abort())
        page.goto(BASE + "/", wait_until="domcontentloaded")
        page.wait_for_function("()=>!!window.app?.canvas && !!LiteGraph?.registered_node_types?.EmptyImage")
        cases = reference(page)
        tmp = Path(folder)
        info = page.request.get(BASE + "/object_info")
        if not info.ok or info.json()["TextToList"].get("python_module") != "custom_nodes.better_cui_fixture":
            raise ValueError("需要项目专用测试后端")
        (tmp / "catalog.json").write_bytes(info.body())
        (tmp / "input.json").write_text(json.dumps(cases), "utf8")
        subprocess.run(["cargo", "test", "--release", "--locked", "--features", "metrics",
                        "primitive_browser_bridge"], cwd=ROOT, check=True,
                       env={**os.environ, "BETTER_CUI_PRIMITIVE_CASES": folder})
        results = json.loads((tmp / "result.json").read_text("utf8"))
        assert len(cases) == len(results) == 6
        for case, result in zip(cases, results):
            compare(page, case, result)
        # 三个目标共享宽度、另一个参数独立控制强度。对照原版编辑、重存和 Rust 再读。
        sample = json.loads((ROOT / "examples" / "primitive.json").read_text("utf8"))
        reference_doc, api = page.evaluate("""async doc=>{
            await app.loadGraphData(doc,true,true)
            const p=app.graph.nodes.find(n=>String(n.id)==='7')
            p.widgets[0].value=640
            p.widgets[0].callback?.(640)
            return JSON.parse(JSON.stringify([app.graph.serialize(),(await app.graphToPrompt()).output]))
        }""", sample)
        assert [api[str(k)]["inputs"]["width"] for k in (1, 2, 3)] == [640] * 3
        assert api["3"]["inputs"]["value"] == 0.67
        assert api == compile_graph(reference_doc, tmp, "roundtrip")
        print("primitive_shared consumers=3 width=640 independent=0.67 api=match submitted=0")
        browser.close()
        # 仅运行内置六节点 CPU 渐变图，检查实际像素发生改变。
        original = json.loads(json.dumps(cases[1]["api"]))
        original["3"]["inputs"]["value"] = 1
        baseline = render_gradient(original, False)
        rust = render_gradient(results[1]["api"], False)
        expected = render_gradient(cases[1]["api"], False)
        assert rust == expected and rust != baseline
        print("primitive_gradient bytes=", len(rust), "changed=true rgb=match")


if __name__ == "__main__":
    main()

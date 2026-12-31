"""调用本地原版前端的数值和下拉控件回调，对照 Rust 的改值、撤销、保存和重开。
只使用合成渐变图，浏览器不能访问外网或提交任务。目录在测试结束后释放。
"""
import argparse
import json
import os
from pathlib import Path
import subprocess
import tempfile

from playwright.sync_api import sync_playwright
from compare import BASE, ROOT


def reference(page, choices):
    # 共享节点建立、原版事件回放、重开和 API 对照。边界处也保留无变化的用例。
    return page.evaluate("""async ([d,choices])=>{
        const rows=[]
        const snapshot=()=>JSON.parse(JSON.stringify(app.graph.serialize()))
        for(const [type,name,initial,steps] of (choices ? [
            ['ImageScaleBy','upscale_method','bilinear',-1],
            ['ImageScaleBy','upscale_method','bilinear',1],
            ['ImageScaleBy','upscale_method','bicubic',1],
            ['ImageScaleBy','upscale_method','nearest-exact',-1],
            ['ImageScaleBy','upscale_method','lanczos',1],
            ['KSampler','sampler_name','euler',1],
            ['KSampler','sampler_name','heun',-1],
            ['KSampler','scheduler','normal',1],
            ['KSampler','scheduler','karras',-1],
            ['KSampler','control_after_generate','fixed',1],
            ['KSampler','control_after_generate','increment',-1],
            ['KSampler','control_after_generate','randomize',1],
        ] : [
            ['EmptyImage','width',768,-1],['EmptyImage','width',768,1],
            ['EmptyImage','height',512,21],['EmptyImage','batch_size',2,-7],
            ['SolidMask','value',0.37,1],['SolidMask','value',0.45,-1],
            ['SolidMask','value',0.19,42],['SolidMask','value',0.94,33],
            ['FeatherMask','left',700,-19],['ImageCompositeMasked','x',120,-28],
            ['PrimitiveInt','value',-17,9],['PrimitiveFloat','value',-0.3,7],
            ['EmptyLatentImage','width',512,3],['EmptyLatentImage','height',24,-7],
            ['KSampler','cfg',7.4,2],['KSampler','steps',12,-14],
            ['LoraLoaderModelOnly','strength_model',0.8,-12]
        ])){
            await app.loadGraphData(structuredClone(d),true,true)
            let node=app.graph._nodes.find(n=>n.type===type)
            if(!node) {
                node=LiteGraph.createNode(type)
                node.pos=[800,600]
                app.graph.add(node)
            }
            // 只构造连线。没有加载权重或执行的请求。保留完整上游，
            // 使 Rust 和原版都能生成执行图，并检查步进不改变其他输入。
            if(type==='KSampler'||type==='LoraLoaderModelOnly'){
                const add=cls=>{const n=LiteGraph.createNode(cls);app.graph.add(n);return n}
                const ckpt=add('CheckpointLoaderSimple')
                ckpt.widgets[0].value='numeric-test.safetensors'
                ckpt.connect(0,node,0)
                if(type==='KSampler'){
                    const encode=add('CLIPTextEncode')
                    ckpt.connect(1,encode,0)
                    encode.connect(0,node,1)
                    encode.connect(0,node,2)
                    add('EmptyLatentImage').connect(0,node,3)
                    node.widgets[1].value='fixed'
                }else{
                    node.widgets[0].value='numeric-lora.safetensors'
                }
            }
            const w=node.widgets.find(w=>w.name===name)
            if(!w||w.type!==(choices?'combo':'number'))throw Error(type+'.'+name)
            w.value=initial
            const doc=snapshot(), canvas=app.canvas
            const dx=Math.abs(steps)===1?(steps===1?node.size[0]-24:24):node.size[0]/2
            const e={canvasX:node.pos[0]+dx,deltaX:steps}
            if(Math.abs(steps)===1)w.onClick({e,node,canvas})
            else w.onDrag({e,node,canvas})
            if(!choices && w.value===initial)throw Error('no change '+type+'.'+name)
            rows.push({input:{doc,field:name,id:node.id,steps},expected:snapshot(),
                type,api:JSON.parse(JSON.stringify((await app.graphToPrompt()).output))})
        }
        return rows
    }""", [json.loads((ROOT / "examples" / ("choices.json" if choices else "gradient.json")).read_text("utf8")), choices])


def values(doc):
    return {str(n["id"]): n.get("widgets_values") for n in doc["nodes"]}


def render_gradient(api, choices):
    """此入口仅对内置渐变和半尺寸缩放示例开放，读取任务自身的 history，不消费其他队列事件。"""
    from io import BytesIO
    import time
    from urllib.parse import urlencode
    from urllib.request import urlopen
    from PIL import Image

    expected = ["EmptyImage", "EmptyImage", "SolidMask", "FeatherMask",
                "ImageCompositeMasked", "PreviewImage"]
    if choices:
        expected.append("ImageScaleBy")
        if api["7"]["inputs"]["scale_by"] != .5:
            raise ValueError("只接受半尺寸缩放")
    if BASE != "http://127.0.0.1:18189" or len(api) != len(expected) or [
        api[str(i)]["class_type"] for i in range(1, len(expected)+1)
    ] != expected:
        raise ValueError("只接受隔离环境中的渐变示例")
    for key in ("1", "2", "3"):
        inputs = api[key]["inputs"]
        if (inputs["width"], inputs["height"], inputs.get("batch_size",1)) != (768,512,1):
            raise ValueError("示例分辨率不匹配")
    with urlopen(BASE + "/prompt", data=json.dumps({"prompt":api}).encode(), timeout=10) as r:
        ident = json.load(r)["prompt_id"]
    deadline = time.monotonic() + 30
    while time.monotonic() < deadline:
        with urlopen(BASE + "/history/" + ident, timeout=10) as r:
            task = json.load(r).get(ident)
        if task:
            if task["status"]["status_str"] != "success":
                raise ValueError("渐变图执行失败")
            saved = task["prompt"][2]
            for key, node in api.items():
                assert saved[key]["class_type"] == node["class_type"]
                assert saved[key]["inputs"] == node["inputs"]
            query = urlencode(task["outputs"]["6"]["images"][0])
            with urlopen(BASE + "/view?" + query, timeout=10) as r:
                image = Image.open(BytesIO(r.read())).convert("RGB")
                assert image.size == ((384,256) if choices else (768,512))
                return image.tobytes()
        time.sleep(.1)
    raise TimeoutError("等待预览超时")


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("--execute-gradient", action="store_true",
                        help="在 18189 隔离后端执行内置渐变图并比较像素")
    parser.add_argument("--choices", action="store_true", help="对照下拉控件和缩放后的渐变图")
    args = parser.parse_args()
    prefix = "choice" if args.choices else "numeric"
    env_key = "BETTER_CUI_CHOICE_CASES" if args.choices else "BETTER_CUI_NUMBER_CASES"
    with sync_playwright() as pw, tempfile.TemporaryDirectory(dir=ROOT / "target") as folder:
        browser = pw.chromium.launch(channel="msedge", headless=True,
                                    args=["--disable-gpu","--disable-background-networking"])
        page = browser.new_page()
        page.route("**/*", lambda r: r.continue_() if r.request.url.startswith(BASE + "/")
                   and "/prompt" not in r.request.url else r.abort())
        page.goto(BASE + "/", wait_until="domcontentloaded")
        page.wait_for_function("()=>!!window.app?.canvas && !!LiteGraph?.registered_node_types?.EmptyImage")
        rows = reference(page, args.choices)
        tmp = Path(folder)
        info = page.request.get(BASE + "/object_info")
        assert info.ok
        catalog = info.body()
        (tmp / "catalog.json").write_bytes(catalog)
        (tmp / "input.json").write_text(json.dumps([r["input"] for r in rows]),"utf8")
        subprocess.run(["cargo", "test", "--release", "--locked", "--", prefix + "_browser_bridge"],
                       cwd=ROOT, check=True, env={**os.environ, env_key:str(tmp)})
        results = json.loads((tmp / "result.json").read_text("utf8"))
        assert len(rows)==len(results)==(12 if args.choices else 17)
        for r, rust in zip(rows,results):
            label = (r["type"],r["input"]["field"],r["input"]["steps"])
            expected = values(r["expected"])
            assert values(rust["doc"])==expected, (label,values(rust["doc"]),expected)
            assert r["api"]==rust["api"], (label, r["api"],rust["api"])
            back = page.evaluate("""async doc=>{
                await app.loadGraphData(doc,true,true)
                return JSON.parse(JSON.stringify({doc:app.graph.serialize(),api:(await app.graphToPrompt()).output}))
            }""",rust["doc"])
            assert values(back["doc"])==expected, (label,values(back["doc"]),expected)
            assert r["api"]==back["api"], label
            print(prefix + "_browser", *label, "value=match api=match reopen=match")
        browser.close()
        if args.execute_gradient:
            if json.loads(catalog)["TextToList"].get("python_module") != "custom_nodes.better_cui_fixture":
                raise ValueError("未检测到测试专用服务")
            if args.choices:
                i, node, field, original, target = 0, "7", "upscale_method", "bilinear", "nearest-exact"
            else:
                i = next(i for i,row in enumerate(rows)
                         if row["type"]=="SolidMask" and row["input"]["steps"]==42)
                node, field, original, target = "3", "value", .19, .61
            reference_api = rows[i]["api"]
            assert reference_api[node]["inputs"][field] == target
            baseline = json.loads(json.dumps(reference_api))
            baseline[node]["inputs"][field] = original
            before = render_gradient(baseline, args.choices)
            actual = render_gradient(results[i]["api"], args.choices)
            expected = render_gradient(reference_api, args.choices)
            assert expected == actual
            changed = sum(before[i:i+3] != actual[i:i+3] for i in range(0,len(actual),3))
            assert changed > 0
            print(f"{prefix}_output pixels={len(actual)//3} changed={changed} max_channel_delta=0")


if __name__ == "__main__":
    main()


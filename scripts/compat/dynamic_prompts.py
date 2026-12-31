"""在隔离前端对照动态提示词的实际序列化结果。只用仓库示例和合成文本，不提交任务。"""
import json
import os
import subprocess
import tempfile
from pathlib import Path

from compare import BASE, ROOT, compile_graph, sync_playwright


def main():
    sample = json.loads((ROOT / "examples/dynamic-prompts.json").read_text("utf8"))
    texts = [
        "中文、🦊、空格", "{海边|山间|天空}", "{|有|}", "{一{甲|乙}|二{丙|丁}}{黑|白}",
        "{未闭合|分支", "}|{{}}", r"\{原样\|保留\}", r"{a\|b|c}", r"{a\}|c}",
        r"\\{a|b}", r"{\\\{a|\\\}b}", "末尾\\", "{末尾\\", "/*a\nb*/{x|y}",
        "A//hide\r\nB//z\u2028尾", "未闭合/*注释", "https://example.invalid/a\nok",
        "/* {a|b} */{x|y}//{z}", r"\/\*x\*\/", "{{A|B}|{C|D}} }",
        "{}{x||y}{{a}|z}", "a/*1*//*2*/b", "{a|{b|c}}//tail\nok",
        "x/**/y} | {a\\|b|🍊}", "a/*x*/{\\{x\\}|y}", "a{b}c",
    ]
    with sync_playwright() as pw, tempfile.TemporaryDirectory(dir=ROOT / "target") as temp:
        folder = Path(temp)
        browser = pw.chromium.launch(channel="msedge", headless=True,
                                    args=["--disable-gpu", "--disable-background-networking"])
        page = browser.new_page()
        page.route("**/*", lambda r: r.continue_() if r.request.url.startswith(BASE + "/")
                   and "/prompt" not in r.request.url else r.abort())
        page.goto(BASE + "/", wait_until="domcontentloaded")
        page.wait_for_function("()=>!!window.app?.canvas && !!LiteGraph?.registered_node_types?.Flux3LayoutPrompt")
        # 仅在本页内为 graphToPrompt 暂时固定抽样位置。每次检查原版保留的工作流值。
        cases = page.evaluate("""async ([doc, texts])=>{
            await app.loadGraphData(doc,true,true)
            const n=app.graph.nodes.find(n=>n.type==='Flux3LayoutPrompt'), rows=[]
            const original=Math.random
            try {
                for(const source of texts){
                    n.widgets[0].value=source
                    for(const q of [0,0.375,0.5,0.999]){
                        Math.random=()=>q
                        const {workflow,output}=await app.graphToPrompt()
                        const saved=workflow.nodes.find(x=>x.type===n.type)
                        if(saved.widgets_values[0]!==source || saved.widgets_values_named.prompt!==source)
                            throw Error('template changed')
                        rows.push({source,q,result:output[n.id].inputs.prompt})
                    }
                }
            }finally{Math.random=original}
            return rows
        }""", [sample, texts])
        assert len(cases) == 4 * len(texts)
        src = folder / "cases.json"
        src.write_text(json.dumps(cases), "utf8")
        subprocess.run(["cargo", "test", "--release", "--locked", "--features", "metrics",
                        "dynamic_prompt_browser"], check=True, cwd=ROOT,
                       env={**os.environ, "BETTER_CUI_DYNAMIC_CASES": str(src)})
        print(f"dynamic_browser cases={len(cases)} fields=match template=match submitted=0")

        # 真实图导出不固定随机源。各候选项有相同文本，检查字面上游和普通连线的区别。
        for mode in ["direct", "primitive", "link", "boxes", "sdxl"]:
            row = page.evaluate("""async ([doc,mode])=>{
                await app.loadGraphData(doc,true,true)
                const n=app.graph.nodes.find(n=>n.type==='Flux3LayoutPrompt')
                const index=n.inputs.findIndex(p=>p.name==='prompt')
                const s='{月亮|{月亮|月亮}}/*test*/'
                n.widgets[0].value=s
                if(mode==='boxes'){
                    const boxes=app.graph.nodes.find(x=>x.type==='CreateBoundingBoxes')
                    boxes.widgets.find(w=>w.name==='editor_state').value=[
                        {x:16,y:32,width:64,height:80,metadata:{desc:'tower',type:'obj',text:'',palette:[]}}
                    ]
                }else if(mode==='sdxl'){
                    // 两个控件必须按各自声明抽取，只构造执行图，不读取任何模型。
                    const loader=LiteGraph.createNode('CheckpointLoaderSimple')
                    const encode=LiteGraph.createNode('CLIPTextEncodeSDXL')
                    app.graph.add(loader)
                    app.graph.add(encode)
                    loader.widgets[0].value='synthetic-test.safetensors'
                    loader.connect(1,encode,0)
                    encode.widgets.find(w=>w.name==='text_g').value='{海边|海边}//hidden'
                    encode.widgets.find(w=>w.name==='text_l').value='灯塔/*hidden*/'
                }else if(mode==='primitive'){
                    n.onInputDblClick(index)
                    const p=app.graph.nodes.find(n=>n.type==='PrimitiveNode')
                    p.widgets[0].value=s
                    p.widgets[0].callback?.(s)
                } else if(mode==='link'){
                    const up=LiteGraph.createNode('PrimitiveStringMultiline')
                    app.graph.add(up)
                    up.widgets[0].value=s
                    up.connect(0,n,index)
                }
                return JSON.parse(JSON.stringify(await app.graphToPrompt()))
            }""", [sample, mode])
            result = compile_graph(row["workflow"], folder, mode)
            assert result == row["output"], (mode, result, row["output"])
            value = result["2"]["inputs"]["prompt"]
            assert isinstance(value, list) if mode == "link" else value == "月亮"
            if mode == "boxes":
                assert result["1"]["inputs"]["editor_state"]["__value__"][0]["metadata"]["desc"] == "tower"
            if mode == "sdxl":
                text = next(n["inputs"] for n in result.values() if n["class_type"] == "CLIPTextEncodeSDXL")
                assert (text["text_g"], text["text_l"]) == ("海边", "灯塔")
            print(f"dynamic_graph mode={mode} api=match submitted=0")
        browser.close()


if __name__ == "__main__":
    main()

"""在隔离服务对照原版合并器的动态槽与执行连接，不读取用户文件或提交任务。"""
import hashlib
import json
import tempfile
import subprocess
from pathlib import Path
from playwright.sync_api import sync_playwright
from compare import BASE, ROOT, compile_graph

MIX = "Lora Stack Combiner (LoraManager)"
STACK = "Lora Stacker (LoraManager)"


def main():
    js = (ROOT/"target/reference/lora_stack_dynamic_inputs.js").read_bytes()
    assert hashlib.sha256(js).hexdigest().upper() == "9798F74A75CB653A07E1DCDFFDD34CA6B42D1165D7C879DF09AA01EFF485EE30"
    doc = json.loads((ROOT/"examples/lora-stack.json").read_text("utf8"))
    output = subprocess.run(["cargo","test","--release","--locked","--features","metrics","lora_stack_port_sequence","--","--nocapture"],
                            cwd=ROOT, capture_output=True, encoding="utf8", check=True).stdout
    native, = [json.loads(line.split("combiner_cases=",1)[1])
               for line in output.splitlines() if "combiner_cases=" in line]
    toggles = (ROOT/"target/reference/trigger_word_toggle.js").read_bytes()
    assert hashlib.sha256(toggles).hexdigest().upper() == "B1246CD349C20409FFFF368F5C09E842950C59088346F9E7C2BEE4B835E51429"
    result = subprocess.run(["cargo","test","--release","--locked","--features","metrics","lora_stack_toggle_sequence","--","--nocapture"],
                            cwd=ROOT, capture_output=True, encoding="utf8", check=True).stdout
    trigger, = [json.loads(line.split("trigger_cases=",1)[1])
                for line in result.splitlines() if "trigger_cases=" in line]
    with tempfile.TemporaryDirectory(dir=ROOT/"target") as tmp, sync_playwright() as pw:
        browser = pw.chromium.launch(channel="msedge", headless=True,
                                     args=["--disable-gpu", "--disable-background-networking"])
        page = browser.new_page(viewport={"width": 1440, "height": 900})
        page.route("**/*", lambda r: r.continue_() if r.request.url.startswith(BASE + "/") else r.abort())
        page.goto(BASE + "/", wait_until="domcontentloaded")
        page.wait_for_function("name => Boolean(window.app?.graph && window.LiteGraph?.registered_node_types?.[name])", arg=MIX)
        # 仅接入合并器的真实回调。其余 Manager Vue 控件未安装，不拿浏览器空值充当对照。
        cases = page.evaluate("""async ([code, mix, stack]) => {
            let ext;
            const env = { registerExtension: x => ext=x, get configuringGraph(){return window.app.configuringGraph} };
            new Function("app",code)(env);
            const graph = app.graph;
            graph.clear();
            await ext.beforeRegisterNodeDef(LiteGraph.registered_node_types[mix], {name: mix}, app);
            const sources = [stack, stack, mix].map((ty,i) => {
                const n=LiteGraph.createNode(ty); n.id=i+8; graph.add(n); return n;
            });
            const [a,b,c]=sources;
            ext.nodeCreated(c, app);
            const result=[];
            async function snapshot(label) {
                const {output}=await app.graphToPrompt();
                result.push({label, names:c.inputs.map(p=>p.name), links:output[String(c.id)].inputs});
            }
            await snapshot("empty");
            a.connect(0,c,0); b.connect(0,c,1); a.connect(0,c,2);
            await snapshot("repeat");
            c.disconnectInput(1);
            await snapshot("detach");
            b.connect(0,c,2);
            await snapshot("rejoin");
            for(let i=3;i<10;i++) sources[i%2].connect(0,c,i);
            await snapshot("ten");
            const saved = (await app.graphToPrompt()).workflow;
            await app.loadGraphData(saved,true,true);
            const reopened=await app.graphToPrompt();
            const node=graph.getNodeById(c.id);
            result.push({label:"reopen",names:node.inputs.map(p=>p.name),links:reopened.output[String(c.id)].inputs});
            return result;
        }""", [js.decode("utf8").split("\n",1)[1],MIX,STACK])
        # 用实际 nodeCreated 回调和 serializeValue，替代 DOM 容器和高亮事件源。
        observed = page.evaluate("""async ([code, initial, clicks])=>{
            let ext;
            const node={comfyClass:"TriggerWord Toggle (LoraManager)", widgets_values:initial,
                widgets:initial.slice(0,3).map(value=>({value})), addInput(){},
                addWidget(type,name,value){const w={type,name,value};this.widgets.push(w);return w}};
            const addTagsWidget=(n,name)=>({widget:n.addWidget("tags",name,[])});
            new Function("app","addTagsWidget","getWheelSensitivity","CONVERTED_TYPE",code)(
                {registerExtension:x=>ext=x},addTagsWidget,()=>1,"hidden");
            await ext.nodeCreated(node);
            await new Promise(resolve=>requestAnimationFrame(()=>requestAnimationFrame(resolve)));
            return clicks.map(index=>{
                const w=node.widgets[index];
                w.value=!w.value;
                w.callback(w.value);
                return structuredClone({values:node.widgets.map(w=>w.value),api:node.tagWidget.serializeValue()});
            });
        }""", ["\n".join(line for line in toggles.decode("utf8").splitlines() if not line.startswith("import ")),
               trigger["initial"],trigger["clicks"]])
        for i,(actual,expected) in enumerate(zip(observed,trigger["cases"],strict=True)):
            assert actual == expected, (i,actual,expected)
        print(f"trigger_callbacks={len(observed)} widget_values_and_api=match")
        browser.close()
        # 使用同一顺序对照 Rust 的 App::action 端口操作和原版回调结果。
        for state, rust in zip(cases, native, strict=True):
            assert state == rust, (state, rust)
            names, links = state["names"], state["links"]
            if state["label"] == "repeat":
                assert compile_graph(doc, Path(tmp), "stack")["10"]["inputs"] == links
            print(f"combiner={state['label']} ports={len(names)} inputs={len(links)} slots_and_links=match")


if __name__ == "__main__":
    main()

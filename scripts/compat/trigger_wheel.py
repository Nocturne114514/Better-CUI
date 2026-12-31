"""离线运行固定版本的 DOM 标签和触发词序列化，逐次对照 Rust 原生输入。"""
import hashlib
import json
import re
import subprocess
from pathlib import Path

from playwright.sync_api import sync_playwright

ROOT = Path(__file__).resolve().parents[2]


def source(name, digest):
    data = (ROOT / "target/reference" / name).read_bytes()
    if hashlib.sha256(data).hexdigest() != digest:
        raise ValueError(name)
    # 依赖通过闭包提供。完整保留 addTagsWidget 和 TriggerWord Toggle 的回调。
    code = data.decode("utf8").replace("export function ", "function ")
    return "\n".join(line for line in code.splitlines() if not line.startswith("import "))


def compare_arrows(page, native):
    """只运行上游箭头与展开按钮的实际回调，隔离模型索引等无关联网逻辑。"""
    widget = source("loras_widget.js", "3cb101aac5f882512e463d4214e457acdcdbed7c0f9fa0d32b6d17bcdaa06c44")
    utils = source("loras_widget_utils.js", "541f4fcaf687b2342fa09b1a3689f1d03254f6dca73a518918c8db4279518103")
    common = utils[utils.index("function parseLoraValue"):utils.index("// Function to directly save")]
    # 匹配同级缩进的回调结尾。缺少任一按钮即失败，避免只验证了重复的同名实现。
    callbacks = []
    for name in ("expandButton", "leftArrow", "rightArrow", "clipLeftArrow", "clipRightArrow"):
        pattern = r"^([ ]*)(const " + name + r" = create.*?^\1\}\);)"
        (_, body), = re.findall(pattern, widget, re.M | re.S)
        callbacks.append(body)
    code = common + "\n".join(callbacks)
    result = page.evaluate("""([initial,code])=>{
        const program = `
            const widget={value:initial}, name=initial[0].name, isExpanded=shouldShowClipEntry(initial[0]);
            const createArrowButton=(_,cb)=>cb, createExpandButton=createArrowButton;
            const getStrengthStepPreference=()=>0.05, renderLoras=()=>{}, updateWidgetValue=v=>widget.value=v;
            ${code}
            const cases=[];
            for (const [click,arg] of [[rightArrow],[clipLeftArrow],[expandButton,false],
                [rightArrow],[expandButton,true],[leftArrow],[clipRightArrow]]) {
                click(arg);
                cases.push(structuredClone(widget.value));
            }
            return cases;
        `;
        return new Function("initial",program)(initial);
    }""", [native["initial"], code])
    if result != native["states"]:
        raise AssertionError("LoRA 箭头或展开按钮回写不一致")
    print(f"lora_arrow_callbacks={len(result)} rows=match")


def compare_list(page, native):
    """在简化的 HTML 容器内驱动插件实际的指针捕获、拖动和松手回调。"""
    events = source("loras_widget_events.js", "7cab08309796e9e5dd48599084bf3aaefe52226e4d6b16d2710dd74e63d1dafe")
    utils = source("loras_widget_utils.js", "541f4fcaf687b2342fa09b1a3689f1d03254f6dca73a518918c8db4279518103")
    widget = source("loras_widget.js", "3cb101aac5f882512e463d4214e457acdcdbed7c0f9fa0d32b6d17bcdaa06c44")
    common = utils[utils.index("function parseLoraValue"):utils.index("// Function to directly save")]
    drop = utils[utils.index("function getDropTargetIndex"):]
    drag = events[events.index("function handleStrengthDrag"):events.index("function handleKeyboardNavigation")]
    toggle = widget[widget.index("const allActive ="):widget.index("// Add label to toggle all")]
    code = "\n".join((common, drop[:drop.index("\n}") + 2], drag, toggle))
    page.set_content("""<style>body{margin:0}div{width:380px;height:32px}button{height:28px}</style>
        <div id="group">group</div><section>
          <div class="lm-lora-entry" id="model"><button class="lm-lora-drag-handle">move</button></div>
          <div class="lm-lora-clip-entry" id="clip">clip</div>
          <div class="lm-lora-entry">muted</div>
        </section>""")
    page.evaluate("""([code,initial])=>{
        const program=`
            const app={canvas:{ds:{scale:1}}}, createDropIndicator=()=>document.createElement("div");
            const states=[], widget={value:initial,callback:v=>states.push(structuredClone(v))};
            const lorasData=widget.value;
            const createToggle=(active,callback)=>()=>callback(!active);
            const updateWidgetValue=v=>{widget.value=v;widget.callback(v)};
            ${code}
            const name=initial[0].name;
            initDrag(document.querySelector("#model"),name,widget);
            initDrag(document.querySelector("#clip"),name,widget,true);
            initHeaderDrag(document.querySelector("#group"),widget);
            initReorderDrag(document.querySelector("button"),name,widget);
            window.finish=()=>{toggleAll();return states;};
        `;
        new Function("initial",program)(initial);
    }""", [code, native["initial"]])
    # 实际鼠标移动跨过中间的 CLIP 行，验证该行不计入落点序号。
    for x, y, dx, dy in [(100, 48, 100, 0), (220, 80, -100, 0),
                         (100, 16, 200, 0), (15, 48, 0, 80)]:
        page.mouse.move(x, y)
        page.mouse.down()
        page.mouse.move(x + dx, y + dy, steps=4)
        page.mouse.up()
    states = page.evaluate("window.finish()")
    if states != native["states"]:
        raise AssertionError(f"上游列表操作与 Rust 不一致，收到 {len(states)} 个状态")
    print("lora_list_dom=5 model=match clip=match scale=match reorder=match all=match")


def compare(native, arrows, gestures):
    tags = source("tags_widget.js", "03aca80f0a035f60a42083dcf063af7bbcc4336e3f3f35b15526b880811446b7")
    toggle = source("trigger_word_toggle.js", "b1246cd349c20409ffff368f5c09e842950c59088346f9e7c2bee4b835e51429")
    with sync_playwright() as pw:
        browser = pw.chromium.launch(channel="msedge", headless=True,
                                     args=["--disable-gpu", "--disable-background-networking"])
        page = browser.new_page(viewport={"width": 1440, "height": 900})
        page.route("**/*", lambda r: r.abort())
        result = page.evaluate("""async ([tags,toggle,initial])=>{
            let ext,host;
            const app={registerExtension:e=>ext=e,canvas:{ds:{scale:1}}};
            const noop=()=>{};
            const create=new Function("app","forwardMiddleMouseToCanvas","forwardWheelToCanvas",
                "copyToClipboard","ensureLmStyles",tags+"\\nreturn addTagsWidget;")(app,noop,noop,noop,noop);
            new Function("app","addTagsWidget","getWheelSensitivity","CONVERTED_TYPE",toggle)(
                app,create,()=>0.02,"hidden");
            const node={comfyClass:"TriggerWord Toggle (LoraManager)",widgets_values:[true,true,true,initial,""],
                widgets:[true,true,true].map(value=>({value})),addInput(){},
                addWidget(type,name,value){ const w={type,name,value};this.widgets.push(w);return w; },
                addDOMWidget(name,type,container,options){
                    host=container; document.body.appendChild(host);
                    const w={name,type,get value(){return options.getValue()},set value(v){options.setValue(v)}};
                    this.widgets.push(w);return w;
                }};
            await ext.nodeCreated(node);
            await new Promise(resolve=>requestAnimationFrame(()=>requestAnimationFrame(resolve)));
            const states=[];
            const save=()=>states.push(structuredClone({tags:node.tagWidget.value,api:node.tagWidget.serializeValue()}));
            for (const [row,dy] of [[0,-1],[0,-1],[1,1],[1,1],[1,-1],[5,1]]) {
                const event=new WheelEvent("wheel",{deltaY:dy*100,bubbles:true,cancelable:true});
                host.children[row].dispatchEvent(event);
                if (!event.defaultPrevented) throw Error("scroll escaped");
                save();
            }
            host.children[0].querySelector("button").click();
            document.querySelectorAll(".lm-trigger-group-editor__items .comfy-tag")[1].click();
            save();
            return states;
        }""", [tags, toggle, native["initial"]])
        compare_arrows(page, arrows)
        compare_list(page, gestures)
        browser.close()
    for i, (js, rust) in enumerate(zip(result, native["states"], strict=True)):
        if js != rust:
            raise AssertionError(f"第 {i+1} 步原版 DOM 与 Rust 标签或提交参数不一致")
    print(f"trigger_wheel_dom={len(result)} consumed=6 member=1 tags_and_api=match")


if __name__ == "__main__":
    output = subprocess.run(["cargo", "test", "--release", "--locked", "--features", "metrics",
                             "trigger_wheel_sequence", "--", "lora_weight_pointer_sequence", "lora_list_sequence",
                             "--nocapture", "--test-threads=1"], cwd=ROOT,
                            capture_output=True, encoding="utf8", check=True).stdout
    data, = [json.loads(line.split("trigger_wheel_cases=",1)[1])
             for line in output.splitlines() if "trigger_wheel_cases=" in line]
    arrows, = [json.loads(line.split("lora_weight_cases=",1)[1])
               for line in output.splitlines() if "lora_weight_cases=" in line]
    gestures, = [json.loads(line.split("lora_list_cases=",1)[1])
                 for line in output.splitlines() if "lora_list_cases=" in line]
    compare(data, arrows, gestures)

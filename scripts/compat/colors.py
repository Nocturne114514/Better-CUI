"""用本机原版 LiteGraph 生成配色与分组尺寸对照，不向浏览器传入用户文件。
仅替换菜单外壳，执行原版回调，收集序列化数据以及重新打开后的执行图。
"""

import json
import os
import subprocess
import tempfile
from pathlib import Path

from playwright.sync_api import sync_playwright
from compare import ROOT, BASE


def cases(page, doc):
    return page.evaluate("""async source=>{
        const rows=[]
        const snapshot=()=>JSON.parse(JSON.stringify(app.graph.serialize()))
        const canvas=app.canvas,C=canvas.constructor
        for(const group of [false,true]){
            for(const tone of [...Object.keys(C.node_colors),'default']){
                await app.loadGraphData(structuredClone(source),true,true)
                const nodes=[1,2,3].map(id=>app.graph.getNodeById(id))
                canvas.deselectAll()
                if(!group)canvas.selectNodes(nodes)
                const item=group?app.graph._groups[0]:nodes[0]
                const ref=snapshot()
                const oldMenu=LiteGraph.ContextMenu, previous=C.active_canvas
                try{
                    C.active_canvas=canvas
                    LiteGraph.ContextMenu=class{constructor(items,opts){
                        const choice=items.find(x=>x.value===(tone==='default'?null:tone))
                        if(!choice)throw Error(tone)
                        opts.callback(choice)
                    }}
                    C.onMenuNodeColors(null,null,null,null,item)
                }finally{
                    C.active_canvas=previous
                    LiteGraph.ContextMenu=oldMenu
                }
                rows.push({input:{doc:ref,group,tone},expected:snapshot(),
                    api:JSON.parse(JSON.stringify((await app.graphToPrompt()).output))})
            }
        }
        for(const resize of [[10,20],[200.5,400.25],[879,1243]]){
            await app.loadGraphData(structuredClone(source),true,true)
            const doc=snapshot()
            if(!app.graph._groups[0].resize(...resize))throw Error('resize')
            rows.push({input:{doc,resize},expected:snapshot(),
                api:JSON.parse(JSON.stringify((await app.graphToPrompt()).output))})
        }
        return rows
    }""",doc)


def signature(doc):
    # 省略字段与显式 null 不能混同。仅浏览器外壳可重建视口和插件附加属性。
    return [[{key:n[key] for key in ('id','color','bgcolor','bounding') if key in n}
             for n in doc[kind]] for kind in ('nodes','groups')]


def check_pixels(page, doc, image):
    """用 Edge 的 Canvas 2D 独立合成 CSS 颜色。采样点对应固定的 1440×900 练习图，
    避开文字、描边、网格点和端口。半透明与预乘舍入允许每通道最多 2 级偏差。
    """
    import base64
    url = "data:image/png;base64," + base64.b64encode(image.read_bytes()).decode()
    checks = page.evaluate("""async ([src,doc])=>{
        const source=new Image()
        source.src=src
        await source.decode()
        if(source.width!==1440||source.height!==900)throw Error('unexpected resolution')
        const target=document.createElement('canvas')
        target.width=source.width
        target.height=source.height
        const frame=target.getContext('2d',{willReadFrequently:true})
        frame.drawImage(source,0,0)
        const ctx=document.createElement('canvas').getContext('2d',{willReadFrequently:true})
        const pixel=(x,y)=>Array.from(frame.getImageData(x,y,1,1).data)
        const bg='#15171c', group=doc.groups[0].color
        const layer=(...colors)=>{
            for(const [c,a] of colors){
                ctx.globalAlpha=a
                ctx.fillStyle=c
                ctx.fillRect(0,0,1,1)
            }
            return Array.from(ctx.getImageData(0,0,1,1).data)
        }
        const body=[[bg,1],[group,.25],['#000',80/255],[doc.nodes[0].bgcolor,1]]
        const header=layer(...body,[doc.nodes[0].color,1])
        return [
            [pixel(300,168),header],[pixel(300,182),header],
            [pixel(250,306),layer(...body)],
            [pixel(292,373),layer([doc.nodes[1].color,1])],
            [pixel(262,519),layer([doc.nodes[1].bgcolor,1])],
            [pixel(186,109),layer([bg,1],[group,.25],[group,.25])],
            [pixel(192,137),layer([bg,1],[group,.25])]
        ]
    }""", [url,doc])
    worst = max(abs(a-b) for actual,expected in checks for a,b in zip(actual,expected))
    assert worst <= 2 and checks[0][0] == checks[1][0], checks
    print(f"css_samples={len(checks)} max_channel_error={worst} header_uniform=true")


def main():
    with sync_playwright() as pw, tempfile.TemporaryDirectory(dir=ROOT / "target") as folder:
        browser = pw.chromium.launch(channel="msedge", headless=True,
                                     args=["--disable-gpu", "--disable-background-networking"])
        page = browser.new_page()
        page.route("**/*", lambda r: r.continue_() if r.request.url.startswith(BASE + "/")
                   and "/prompt" not in r.request.url else r.abort())
        page.goto(BASE + "/", wait_until="domcontentloaded")
        page.wait_for_function("()=>!!window.app?.canvas && !!LiteGraph?.registered_node_types?.EmptyImage")
        doc = json.loads((ROOT / "examples/colors.json").read_text("utf8"))
        doc["nodes"][0]["flags"]["pinned"] = True
        doc["nodes"][1]["flags"]["collapsed"] = True
        refs = cases(page, doc)
        assert len(refs) == 23
        tmp = Path(folder)
        (tmp / "input.json").write_text(json.dumps([r["input"] for r in refs]), "utf8")
        subprocess.run(["cargo","test","--release","--locked","--","color_browser_bridge"],
                       cwd=ROOT, check=True, env={**os.environ,"BETTER_CUI_COLOR_CASES":str(tmp)})
        rust = json.loads((tmp / "result.json").read_text("utf8"))
        assert len(refs) == len(rust)
        for r, actual in zip(refs, rust):
            op = r["input"].get("tone","resize")
            mode = "group" if r["input"].get("group",True) else "nodes"
            expected = signature(r["expected"])
            assert signature(actual) == expected, (op,mode,signature(actual),expected)
            back = page.evaluate("""async doc=>{
                await app.loadGraphData(doc,true,true)
                return JSON.parse(JSON.stringify({doc:app.graph.serialize(),api:(await app.graphToPrompt()).output}))
            }""",actual)
            assert signature(back["doc"]) == expected, (op,mode,signature(back["doc"]),expected)
            assert back["api"] == r["api"], (op,mode)
            print(f"color_browser kind={mode} op={op} fields=match reopen=match api=match",flush=True)
        path = tmp / "frame.png"
        subprocess.run([ROOT / "target/release/Better-CUI.exe", "examples/colors.json",
                        "--render", path], cwd=ROOT, check=True)
        check_pixels(page, doc, path)
        browser.close()


if __name__ == "__main__":
    main()


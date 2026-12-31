"""对照原版 LiteGraph 的三个菜单，验证几何位置、重开和执行图。
仅使用内置渐变图。页面保持离线提交限制，Rust 不读取期望值。
"""
import json
import math
import os
from pathlib import Path
import subprocess
import tempfile

from playwright.sync_api import sync_playwright
from compare import BASE, ROOT


def positions(doc):
    return {str(n["id"]): list(n["pos"]) for n in doc["nodes"]}


def check(expected, doc):
    actual = positions(doc)
    assert actual.keys() == expected.keys()
    for key, pos in expected.items():
        assert len(actual[key]) == 2
        for x, y in zip(pos, actual[key]):
            assert math.isclose(x, y, rel_tol=0., abs_tol=1e-7), (key, pos, actual[key])


def cases(page, doc):
    # 原版菜单先枚举项目，再回调实际命令。只替换弹窗外壳，避免自动化
    # 依赖当前语言和 DPI。选中顺序从画布读取，特别覆盖相同起点。
    return page.evaluate("""async source=>{
        const result=[]
        const snapshot=()=>JSON.parse(JSON.stringify(app.graph.serialize()))
        const options=['Top','Bottom','Left','Right']
        const dist=['Horizontally','Vertically']
        for (const kind of ['node','edge','spaced','overlap','ties','wide']) {
            for (const op of (['node','edge'].includes(kind)?options:dist)) {
                await app.loadGraphData(structuredClone(source),true,true)
                const canvas=app.canvas, C=canvas.constructor
                const ns=[1,2,3,4].map(i=>app.graph.getNodeById(i))
                const xy={
                    spaced:[-20.25,310.5,672.75,1387.25],
                    overlap:[0,40,80,120], ties:[0,0,0,853],
                    wide:[0,310,430,550]
                }[kind]
                for (const [i,n] of ns.entries()) {
                    n.setPos(xy?xy[i]:[15,321.25,627,952][i],xy?xy[i]:[418.75,-35,185,804][i])
                    n.size=kind==='wide'&&i===1?[1150,850]:[250+17*i,186+13*i]
                }
                const order=[ns[2],ns[0],ns[3],ns[1]]
                canvas.selectNodes(order)
                const ids=[...canvas.selectedItems].map(n=>n.id)
                if(ids.length!==4)throw Error('selection')
                const anchor=kind==='node'?ns[2]:null
                const doc=snapshot()
                const previous=C.active_canvas,oldMenu=LiteGraph.ContextMenu
                let called=false
                try{
                    C.active_canvas=canvas
                    LiteGraph.ContextMenu=class{constructor(items,opts){
                        if(!items.includes(op))throw Error(op)
                        opts.callback(op)
                        called=true
                    }}
                    const menu=kind==='edge'?canvas.getCanvasMenuOptions():canvas.getNodeMenuOptions(ns[2])
                    const handler=kind==='edge'?C.onGroupAlign:kind==='node'?C.onNodeAlign:C.createDistributeMenu
                    const item=menu.find(it=>it?.callback===handler)
                    item.callback(item,null,null,null,anchor)
                } finally {
                    LiteGraph.ContextMenu=oldMenu
                    C.active_canvas=previous
                }
                if(!called)throw Error('no action')
                result.push({input:{doc,op,anchor:anchor?.id??null,ids},
                    kind,expected:snapshot(),api:JSON.parse(JSON.stringify((await app.graphToPrompt()).output))})
            }
        }
        const commands=['Up','Down','NudgeLeft','NudgeRight'].map(op=>[op,10])
        for(const [op,step] of [...commands,['Snap',10],['Snap',33]]){
            await app.loadGraphData(structuredClone(source),true,true)
            const c=app.canvas
            const nodes=[1,2,3,4].map(i=>app.graph.getNodeById(i))
            nodes.forEach((n,j)=>n.setPos([-25,-15,7.5,32][j],[37,85.25,792,127][j]))
            c.selectNodes(nodes)
            const doc=snapshot(), ids=[...c.selectedItems].map(n=>n.id)
            if(op==='Snap'){
                const old=LiteGraph.CANVAS_GRID_SIZE
                try {
                    LiteGraph.CANVAS_GRID_SIZE=step
                    c._processDraggedItems({shiftKey:true})
                }finally{LiteGraph.CANVAS_GRID_SIZE=old}
            }else{
                const cmd='Comfy.Canvas.MoveSelectedNodes.'+op.replace('Nudge','')
                await app.extensionManager.command.execute(cmd)
            }
            result.push({input:{doc,op,step,ids},kind:'grid'+step,
                expected:snapshot(),api:JSON.parse(JSON.stringify((await app.graphToPrompt()).output))})
        }
        return result
    }""", doc)


def main():
    with sync_playwright() as pw, tempfile.TemporaryDirectory(dir=ROOT / "target") as folder:
        browser = pw.chromium.launch(channel="msedge", headless=True,
                                     args=["--disable-gpu", "--disable-background-networking"])
        page = browser.new_page()
        page.route("**/*", lambda r: r.continue_() if r.request.url.startswith(BASE + "/")
                   and "/prompt" not in r.request.url else r.abort())
        page.goto(BASE + "/", wait_until="domcontentloaded")
        page.wait_for_function("()=>!!window.app?.canvas && !!LiteGraph?.registered_node_types?.EmptyImage")
        doc = json.loads((ROOT / "examples/gradient.json").read_text("utf8"))
        doc["nodes"][0]["flags"]["pinned"] = True
        doc["nodes"][1]["flags"]["collapsed"] = True
        refs = cases(page, doc)
        assert len(refs) == 22
        tmp = Path(folder)
        (tmp / "input.json").write_text(json.dumps([r["input"] for r in refs]), "utf8")
        subprocess.run(["cargo","test","--release","--locked","--","layout_browser_bridge"],
                       cwd=ROOT, check=True, env={**os.environ,"BETTER_CUI_LAYOUT_CASES":str(tmp)})
        rust = json.loads((tmp / "result.json").read_text("utf8"))
        assert len(refs) == len(rust)
        for r, actual in zip(refs, rust):
            expected = positions(r["expected"])
            assert expected != positions(r["input"]["doc"])
            check(expected, actual)
            back = page.evaluate("""async doc=>{
                await app.loadGraphData(doc,true,true)
                return JSON.parse(JSON.stringify({doc:app.graph.serialize(),api:(await app.graphToPrompt()).output}))
            }""",actual)
            check(expected, back["doc"])
            assert back["api"] == r["api"]
            print(f"layout_browser kind={r['kind']} op={r['input']['op']} geometry=match reopen=match api=match",flush=True)
        browser.close()


if __name__ == "__main__":
    main()

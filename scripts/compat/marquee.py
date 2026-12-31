"""用原版 Canvas2D 框选与原版命令独立生成连线选择基准。"""
import json
from pathlib import Path
import sys
from playwright.sync_api import sync_playwright
from compare import BASE, ROOT


def cases():
    # 矩形为 x、y、宽、高，保留反向拖动。空白区、仅包围盒相交、
    # 实际横穿、经过分线点和已隐藏分支分别测试，不能只测全部选中。
    for name in ("gradient", "stacked-reroutes", "link-badges"):
        sample = json.loads((ROOT / f"examples/{name}.json").read_text("utf8"))
        if name == "stacked-reroutes":
            yield "shared", sample
            # 同一个输出两支共用路径，其中一支隐藏时不能被批量断线。
            sample["extra"]["linkPresentation"] = {"6":{"hidden":True,"label":"Branch"}}
        yield name, sample


def main():
    with sync_playwright() as pw:
        browser = pw.chromium.launch(channel="msedge", headless=True,
                                     args=["--disable-gpu", "--disable-background-networking"])
        page = browser.new_page(viewport={"width": 1500, "height": 1000})
        page.route("**/*", lambda r: r.continue_() if r.request.url.startswith(BASE + "/")
                   and "/prompt" not in r.request.url else r.abort())
        page.goto(BASE + "/", wait_until="domcontentloaded")
        page.wait_for_function("()=>!!window.app?.canvas && !!LiteGraph?.registered_node_types?.EmptyImage")
        result = {}
        for name, doc in cases():
            result[name] = page.evaluate("""async doc=>{
                const output=[]
                const pinia=[...document.querySelectorAll('[data-v-app]')].find(e=>e.__vue_app__?.config.globalProperties.$pinia).__vue_app__.config.globalProperties.$pinia
                const boxes=[[260,1,28,98],[296,265,-44,-261],[402,69,46,25],
                    [421,36,9,17],[348,12,28,17],[523,105,52,61],[416,115,34,21],
                    [310,88,38,42],[216,5,60,45],[873,122,52,65],[254,370,20,100],
                    [350,12,15,234],[253,3,20,88,"shift"],[253,3,20,88,"alt"]]
                await app.loadGraphData(doc,true,true)
                const c=app.canvas
                c.ds.scale=.85;c.ds.offset[0]=126;c.ds.offset[1]=255
                for(const mode of ['SPLINE','LINEAR','STRAIGHT','HIDDEN']){
                    c.links_render_mode=LiteGraph[mode+'_LINK']
                    c.deselectAll()
                    c.setDirty(true,true);c.draw(true,true)
                    for(const [x,y,w,h,mod] of boxes){
                        c.deselectAll()
                        c._handleMultiSelect({canvasX:x+w,canvasY:y+h,ctrlKey:true,shiftKey:mod==='shift',altKey:mod==='alt'},[x,y,w,h])
                        const selected=pinia._s.get("linkSelection").selection
                        const ids=selected?.links.map(l=>l.id).sort((a,b)=>a-b)??[]
                        output.push({mode,rect:[x,y,w,h],mod:mod??"",ids})
                    }
                }
                return output
            }""", doc)
        # 直接执行原版命令，核对共享段删除和显隐。已隐藏的一支保留名称。
        actions = 0
        for name, doc in cases():
            if name not in ("shared","stacked-reroutes"):
                continue
            for op in ("Hide", "Delete"):
                summary = page.evaluate("""async ([doc,op])=>{
                    await app.loadGraphData(doc,true,true)
                    const c=app.canvas
                    c.ds.scale=.85;c.ds.offset[0]=126;c.ds.offset[1]=255
                    c.links_render_mode=LiteGraph.SPLINE_LINK
                    c.deselectAll()
                    c.setDirty(true,true);c.draw(true,true)
                    c._handleMultiSelect({canvasX:288,canvasY:99,ctrlKey:true},[260,1,28,98])
                    await app.extensionManager.command.execute('Comfy.Canvas.'+op+'SelectedLinks')
                    const g=app.graph.serialize()
                    return [g.links.map(l=>l[0]).sort((a,b)=>a-b),g.extra.linkPresentation??{}]
                }""",[doc,op])
                links, records = summary
                selected = [2,6] if name=="shared" else [2]
                expected = dict(doc["extra"].get("linkPresentation",{}))
                if op=="Hide":
                    expected.update({str(i):{"hidden":True} for i in selected})
                assert links == [i for i in range(1,7) if op=="Hide" or i not in selected], summary
                assert expected == records, summary
                actions += 1
        print("marquee_commands actions=",actions)
        browser.close()
    p = Path(__file__).with_name("marquee.json")
    if sys.argv[1:] == ["--capture"]:
        with p.open("x",encoding="utf8") as out:
            json.dump(result,out,separators=(",",":"))
            out.write("\n")
    assert json.loads(p.read_text("utf8")) == result
    print("marquee_browser", {k:(len(v),sum(bool(row["ids"]) for row in v)) for k,v in result.items()})


if __name__ == "__main__":
    main()

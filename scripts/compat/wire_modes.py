"""原版画布对照，只向隔离服务读取三份内置分线图所需的前端资源。"""
import json
from pathlib import Path
import sys
from playwright.sync_api import sync_playwright
from compare import BASE, ROOT


def trace(page, doc):
    # 在 Canvas2D 写入折线路径时取样。边框与线芯可能各描一次同一条路径。
    # 不从 Rust 读取几何数据，不使用 Bézier 控制点推断端口朝向。
    return page.evaluate("""async doc=>{
        await app.loadGraphData(doc,true,true)
        const c=app.canvas,renderer=c.linkRenderer.pathRenderer
        const saved=c.links_render_mode,original=renderer.buildPolylinePath,draw=renderer.drawLink
        if(!original)throw Error(Object.getOwnPropertyNames(Object.getPrototypeOf(renderer)).join(','))
        c.ds.scale=.85;c.ds.offset[0]=126;c.ds.offset[1]=255
        const result={}
        try {
            for(const mode of ['LINEAR','STRAIGHT','HIDDEN']){
                c.links_render_mode=LiteGraph[mode+'_LINK']
                const rows=[]
                let active=null
                renderer.drawLink=function(ctx,m,h){
                    active=[Number(m.id),[]]
                    const value=draw.call(this,ctx,m,h)
                    if(active[1].length<2)throw Error("missing line "+m.id)
                    rows.push(active)
                    active=null
                    return value
                }
                renderer.buildPolylinePath=function(path,points){
                    if(active && !active[1].length){
                        for(const p of points){
                            const last=active[1].at(-1)
                            if(!last || p.x!==last[0] || p.y!==last[1])active[1].push([p.x,p.y])
                        }
                    }
                    return original.call(this,path,points)
                }
                c.setDirty(true,true)
                c.draw(true,true)
                result[mode]=rows
            }
        } finally {
            renderer.drawLink=draw
            renderer.buildPolylinePath=original
            c.links_render_mode=saved
        }
        return result
    }""", doc)


def main():
    with sync_playwright() as pw:
        browser = pw.chromium.launch(channel="msedge", headless=True,
                                     args=["--disable-gpu","--disable-background-networking"])
        page = browser.new_page(viewport={"width":1500,"height":1000})
        page.route("**/*",lambda r:r.continue_() if r.request.url.startswith(BASE + "/")
                   and "/prompt" not in r.request.url else r.abort())
        page.goto(BASE + "/",wait_until="domcontentloaded")
        page.wait_for_function("()=>!!window.app?.canvas && !!LiteGraph?.registered_node_types?.EmptyImage")
        result = {}
        for name in ("floating", "floating-input", "stacked-reroutes"):
            doc = json.loads((ROOT / f"examples/{name}.json").read_text("utf8"))
            result[name] = trace(page,doc)
        browser.close()
    assert all(not v["HIDDEN"] for v in result.values())
    assert all(sum(len(v[m]) for v in result.values())==27 for m in ("LINEAR","STRAIGHT"))
    golden = Path(__file__).with_name("wire-modes.json")
    if sys.argv[1:]==["--capture"]:
        with golden.open("x",encoding="utf8") as out:
            json.dump(result,out,separators=(",",":"))
            out.write("\n")
    assert json.loads(golden.read_text("utf8"))==result
    print("wire_modes_browser fixtures=3 linear=27 straight=27 hidden=0")


if __name__ == "__main__":
    main()

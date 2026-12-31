"""以本地原版 1.58.5 验证单线标签的存储、端口位置和执行图。"""
from pathlib import Path
import json
import sys
from playwright.sync_api import sync_playwright
from compare import BASE, ROOT


def main():
    # 只接受内置的合成例子与本次 Rust 回写结果，浏览器禁止排队。
    sample = json.loads((ROOT / "examples/stacked-reroutes.json").read_text("utf8"))
    fields = {"2": {"hidden": True, "label": "Base"}, "6": {"hidden": True, "label": "Branch"},
              "3": {"hidden": True}, "1": {"label": "Keep"}}
    if len(sys.argv) == 2:
        doc = json.loads(Path(sys.argv[1]).read_text("utf8"))
        # 在加载网页前确认是内置样例，以免传错路径而把别的工作流送入浏览器。
        expected = json.loads(json.dumps(sample))
        expected["extra"]["linkPresentation"] = fields
        assert doc == expected
    else:
        doc = json.loads(json.dumps(sample))
        doc["extra"]["linkPresentation"] = fields
    with sync_playwright() as pw:
        browser = pw.chromium.launch(channel="msedge", headless=True,
                                     args=["--disable-gpu", "--disable-background-networking"])
        page = browser.new_page(viewport={"width": 1500, "height": 1000})
        page.route("**/*", lambda r: r.continue_() if r.request.url.startswith(BASE + "/")
                   and "/prompt" not in r.request.url else r.abort())
        page.goto(BASE + "/", wait_until="domcontentloaded")
        page.wait_for_function("()=>!!window.app?.canvas && !!LiteGraph?.registered_node_types?.EmptyImage")
        data = page.evaluate("""async ([sample,doc])=>{
            await app.loadGraphData(sample,true,true)
            const baseline=(await app.graphToPrompt()).output
            await app.loadGraphData(doc,true,true)
            const c=app.canvas,ctx=CanvasRenderingContext2D.prototype,fn=ctx.fillText
            const labels=[]
            c.ds.scale=.85;c.ds.offset[0]=126;c.ds.offset[1]=255
            try{
                ctx.fillText=function(text,x,y,...args){
                    if(this.font.includes('11px') && ['Base','Branch','IMAGE','Keep'].includes(text))
                        labels.push([text,x,y,this.textAlign,this.measureText(text).width])
                    return fn.call(this,text,x,y,...args)
                }
                c.setDirty(true,true);c.draw(true,true)
            }finally{ctx.fillText=fn}
            const {workflow,output}=await app.graphToPrompt()
            return {baseline,output,labels,fields:workflow.extra.linkPresentation}
        }""", [sample,doc])
        browser.close()
    assert data["baseline"] == data["output"]
    assert data["fields"] == fields, data["fields"]
    print("link_badges", data["labels"])
    assert sorted(v[0] for v in data["labels"]) == sorted(["Base","Branch","IMAGE"]*2)
    print("link_badges_browser labels=6 hidden=3 presentation=match output=match")


if __name__ == "__main__":
    main()

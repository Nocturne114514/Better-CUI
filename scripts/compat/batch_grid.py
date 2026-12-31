"""用已安装的原版 Canvas 预览控件测量批量输出，仅在临时 CPU 服务执行项目的无模型示例。"""
import json
import subprocess
from pathlib import Path
from tempfile import TemporaryDirectory
from playwright.sync_api import sync_playwright
from node_stars import ROOT, URL, check

# 尺寸以节点逻辑坐标记录。既测大小不同但长宽比相同的图，也测混排和不满行。
CASES = [
    ([360, 240], [[512, 512]] * 12),
    ([600, 200], [[768, 512]] * 7),
    ([183, 420], [[180, 360], [240, 480]] * 5),
    ([250, 200], [[32, 32]] * 3),
    ([443, 270], [[128, 96], [512, 512], [96, 128], [512, 128], [48, 135]]),
    ([300, 220], [[256, 256]] * 37),
    ([510, 350], [[1024, 512]] * 16),
    ([250, 200], [[32, 18]]),
    ([320, 225], [[1023, 769]]),
    ([180, 275], [[513, 1279]]),
]


def exercise(user, account, env):
    with sync_playwright() as pw:
        browser = pw.chromium.launch(channel="msedge", headless=True,
            args=["--disable-gpu", "--disable-background-networking"])
        page = browser.new_page(viewport={"width":1600, "height":1000}, locale="zh-CN")
        page.route("**/*", lambda r: r.continue_() if r.request.url.startswith(URL + "/")
                   and "/prompt" not in r.request.url else r.abort())
        page.add_init_script(f"localStorage['Comfy.userId']={json.dumps(account)};localStorage['Comfy.userName']='镜头组'")
        page.goto(URL, wait_until="domcontentloaded")
        page.wait_for_function("()=>Boolean(window.app?.graph && window.LiteGraph?.registered_node_types?.PreviewImage)")
        page.wait_for_timeout(900)
        page.keyboard.press("Escape")
        cases = page.evaluate("""async cases=>{
            const results=[]
            app.graph.clear()
            const canvas=app.canvas
            // 原版的 pointer_is_down 是只读 getter。仅在隔离会话注入按下和松开状态，
            // 不覆写绘制、命中、选择、键盘或排版方法。
            Object.defineProperty(canvas,'pointer_is_down',{value:false,writable:true,configurable:true})
            const settings=app.ui.settings
            for (const show of [true, false]) {
              await settings.setSettingValue('Comfy.Node.AllowImageSizeDraw',show)
              for(const [[width,height],sizes] of cases){
                const node=LiteGraph.createNode('PreviewImage')
                app.graph.add(node)
                // 内存 Canvas 充当已解码的预览，绘制过程只记录实际 drawImage 的目标矩形。
                const ctx=document.createElement('canvas').getContext('2d')
                const draws=[], labels=[]
                ctx.fillText=(text,x,y)=>{if (text.includes(' × ')) labels.push([text,x,y])}
                ctx.drawImage=(image,...args)=>draws.push(args)
                node.imgs=sizes.map(([w,h])=>{
                    const c=document.createElement('canvas')
                    c.width=c.naturalWidth=w
                    c.height=c.naturalHeight=h
                    return c
                })
                node.onDrawBackground(ctx)
                const widget=node.widgets.find(w=>w.name==='$$canvas-image-preview')
                widget.y=0
                widget.computedHeight=height
                node.size[0]=width
                node.imageIndex=null
                const draw=()=>widget.drawWidget(ctx,node)
                // 单张不生成 imageRects。批量额外采集最后一张展开后的矩形和文字基线。
                const many=sizes.length>1
                draw()
                await Promise.resolve()
                const rects=many ? structuredClone(node.imageRects) : []
                if(many){
                    node.imageIndex=sizes.length-1
                    draw()
                    await Promise.resolve()
                    node.imageIndex=null
                    draw()
                }
                const selected=draws[many?sizes.length:0]
                const label=labels[0]??null
                if(!many){
                    results.push({width,height,sizes,show,selected,label})
                    app.graph.remove(node)
                    continue
                }
                const path=[]
                const key=k=>{node.onKeyDown(new KeyboardEvent('keydown',{key:k}));path.push(node.imageIndex)}
                const click=(x,y)=>{
                    canvas.graph_mouse[0]=node.pos[0]+x
                    canvas.graph_mouse[1]=node.pos[1]+y
                    canvas.pointer_is_down=true
                    draw()
                    canvas.pointer_is_down=false
                    draw()
                    path.push(node.imageIndex)
                }
                const [x,y,w,h]=rects.at(-1)
                click(x+w/2,y+h/2)
                click(width-25,height-25-(show?15:0))
                key('ArrowLeft')
                key('ArrowRight')
                key('Escape')
                click(x+w/2,y+h/2)
                click(width-25,25)
                await Promise.resolve()
                results.push({width,height,sizes,rects,path,draws:draws.slice(0,sizes.length),show,selected,label})
                app.graph.remove(node)
              }
            }
            return results
        }""", CASES)
        browser.close()
    for c in cases:
        n=len(c['sizes'])
        assert c.get('selected') and bool(c['label']) == c['show'], c
        if n==1:
            continue
        assert c["path"] == [n-1,0,n-1,0,None,n-1,None], c['path']
        assert len(c["rects"]) == len(c["draws"]) == n
    path=user.parent/"reference.json"
    path.write_text(json.dumps(cases),"utf8")
    print("browser_batch",len(cases),"size_labels",sum(bool(c['label']) for c in cases),flush=True)
    subprocess.run(["cargo","test","--locked","--offline","--release","--features","metrics",
                    "--","batch_grid_original","batch_roundtrip_and_keyboard","--ignored","--nocapture","--test-threads=1"],cwd=ROOT,check=True,
                    env={**env,"BETTER_CUI_BATCH_RECTS":str(path),"BETTER_CUI_BATCH_ACCOUNT":account,
                         "BETTER_CUI_TEST_SERVER":URL})


if __name__=="__main__":
    with TemporaryDirectory(prefix="better-cui-grid-") as tmp:
        check(Path(tmp), exercise)

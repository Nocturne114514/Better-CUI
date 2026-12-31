"""逐帧比较 Rust 与本机原版 LiteGraph 的选区适应动画。只使用内置合成图。"""
import json
import os
import subprocess
import tempfile
from pathlib import Path

from playwright.sync_api import sync_playwright
from compare import BASE, ROOT


def browser_trace(page, case):
    # 让原版代码在固定时间点推进。只替换本次同步回调中的时钟和调度，
    # 计算选区、缓动、倍率与偏移仍交给原版。Rust 的采样结果不会传给页面。
    return page.evaluate("""async ({doc,kind,nodes,points,viewport,start})=>{
        await app.loadGraphData(structuredClone(doc),true,true)
        const c=app.canvas, ds=c.ds
        c.draw(true,true)
        c.deselectAll()
        const items=nodes.map(id=>app.graph.getNodeById(id))
        for(const id of points)items.push(app.graph.reroutes.get(id))
        if(kind==='group')items.push(app.graph._groups[0])
        if(items.length)c.selectItems(items)
        if(c.selectedItems.size!==items.length)throw Error('selection '+kind)
        const [w,h]=viewport
        const [x,y,z]=start
        ds.scale=z
        ds.offset=[w/(2*z)-x,h/(2*z)-y]
        const now=performance.now,raf=window.requestAnimationFrame,caf=window.cancelAnimationFrame
        let cb
        const frames=[]
        try{
            performance.now=()=>1000
            window.requestAnimationFrame=f=>{cb=f;return 1}
            window.cancelAnimationFrame=()=>{}
            c.fitViewToSelectionAnimated({viewport:[0,0,w,h]})
            for(const ms of [0,35,87,140,175,220,275,315,350,410]){
                const fn=cb
                cb=null
                if(fn)fn(1000+ms)
                frames.push([w/(2*ds.scale)-ds.offset[0],h/(2*ds.scale)-ds.offset[1],ds.scale])
            }
        }finally{
            performance.now=now
            window.requestAnimationFrame=raf
            window.cancelAnimationFrame=caf
        }
        return frames
    }""", {k: v for k, v in case.items() if k != "trace"})


def main():
    with tempfile.TemporaryDirectory(dir=ROOT/"target") as tmp:
        # 也可指定已构建的测试程序，在单线程完整回归外单独输出合成轨迹。
        out = Path(tmp)/"frames.json"
        binary = os.environ.get("BETTER_CUI_TEST_EXE")
        command = [binary] if binary else ["cargo","test","--release","--locked","--features","metrics","--"]
        subprocess.run([*command, "camera_frame_matrix", "--nocapture"], cwd=ROOT, check=True,
                       env={**os.environ,"BETTER_CUI_FRAME_TRACE":str(out)})
        cases = json.loads(out.read_text("utf8"))
    assert len(cases) == 9
    with sync_playwright() as pw:
        browser = pw.chromium.launch(channel="msedge",headless=True,
                                     args=["--disable-gpu","--disable-background-networking"])
        page = browser.new_page()
        page.route("**/*", lambda r: r.continue_() if r.request.url.startswith(BASE + "/")
                   and "/prompt" not in r.request.url else r.abort())
        page.goto(BASE+"/",wait_until="domcontentloaded")
        page.wait_for_function("()=>!!window.app?.canvas && !!LiteGraph?.registered_node_types?.EmptyImage")
        peak = [0.,0.,0.]
        for case in cases:
            ref = browser_trace(page,case)
            assert len(ref)==len(case["trace"])==10
            for i,(expected,actual) in enumerate(zip(ref,case["trace"])):
                for j,(x,y) in enumerate(zip(expected,actual)):
                    error = abs(x-y)
                    peak[j] = max(peak[j],error)
                    assert error < (0.001 if j<2 else 0.00001), (case["kind"],i,expected,actual)
        print(f"camera_browser cases={len(cases)} frames={len(cases)*10} max_center={max(peak[:2]):.7f} max_zoom={peak[2]:.8f}")
        browser.close()


if __name__=="__main__":
    main()

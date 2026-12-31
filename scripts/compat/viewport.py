"""在隔离后端打开 Rust 生成的合成图，用原版事件循环实测完成前景绘制的间隔。
不加载任何用户文件，不执行工作流。输出是浏览器 Canvas 的回调数据，
与原生窗口的 present 间隔存在口径差异，不能解释为显示器实际帧率。
"""
import argparse
import json
import subprocess
import tempfile
from pathlib import Path
from playwright.sync_api import sync_playwright
from compare import ROOT, BASE, EXE

# 复用客户端监听器，避免每轮请求中额外调用一次同步 draw 产生双重绘制。
MEASURE = """async data => {
    const {doc, bounds} = data
    const app = window.app
    const nn = doc.nodes.length
    const nl = doc.links.length
    await app.loadGraphData(doc, true, true)
    const c = app.canvas
    if (app.graph._nodes.length !== nn || app.graph.links.size !== nl)
        throw Error("导入后节点或连线数不一致")
    if (c.canvas.width !== 2160 || c.canvas.height !== 1350)
        throw Error("前端物理分辨率不一致")
    const paint = c.drawFrontCanvas
    const ds = c.ds
    const millis = []
    let issued = 0, completed = 0, visible = 0, minVisible = Infinity
    const [x, y, w, h] = bounds
    const z = Math.min((1440-86)/w, (820-92)/h, 1.35)
    function camera(t){
        const zoom = z*(1 + 0.22*(1-Math.cos(t*1.7)))
        ds.scale = zoom
        ds.offset[0] = (720 + 90*Math.sin(t))/zoom - x
        ds.offset[1] = (458 + 45*Math.sin(t*2))/zoom - y
        c.setDirty(true, true)
    }
    camera(0)
    await new Promise(resolve => setTimeout(resolve, 650))
    // 只在计时前检查一次可见连线。旧版 visible_links 可能仍是空数组，
    // 新版会把实际绘制的路径收集到 renderedPaths。
    const visiblePaths = Math.max(c.renderedPaths?.size || 0, c.visible_links?.length || 0)
    const linkMode = c.links_render_mode
    const start = performance.now()
    // 只记录由本轮相机更新触发的首次绘制，排除插件额外重画和空闲帧。
    c.drawFrontCanvas = function(...args) {
        const result = paint.apply(this,args)
        if (issued !== completed) {
            completed = issued
            millis.push(performance.now())
            visible = Math.max(visible, this.visible_nodes.length)
            minVisible = Math.min(minVisible, this.visible_nodes.length)
        }
        return result
    }
    try {
        await new Promise(resolve => {
            function schedule(){
                const t = (performance.now()-start)/1000
                if(t>=12) return resolve()
                camera(t)
                ++issued
                requestAnimationFrame(schedule)
            }
            requestAnimationFrame(schedule)
        })
    } finally {
        c.drawFrontCanvas = paint
    }
    const seconds = (performance.now()-start)/1000
    if (millis.length<2 || visible < nn*0.95 || !(minVisible>0))
        throw Error("未观测到足够的真实画布绘制")
    const intervals = millis.slice(1).map((v,i)=>v-millis[i]).sort((a,b)=>a-b)
    const pct = p => +intervals[Math.ceil(intervals.length*p/100)-1].toFixed(2)
    return {nodes:nn, links:nl, width:c.canvas.width,height:c.canvas.height,
            minVisible,visible,visiblePaths,linkMode,issued,painted:millis.length,seconds:+seconds.toFixed(2),
            fps:+(millis.length/seconds).toFixed(1), p50_ms:pct(50),p95_ms:pct(95),p99_ms:pct(99)}
}"""


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--long-only", action="store_true", help="仅检查跨多行的千节点图")
    parser.add_argument("--default-gpu", action="store_true", help="不传 --disable-gpu 并报告浏览器实际状态")
    options = parser.parse_args()
    with sync_playwright() as pw, tempfile.TemporaryDirectory(dir=ROOT / "target") as td:
        flags = ["--disable-background-networking"]
        if not options.default_gpu:
            flags.append("--disable-gpu")
        browser = pw.chromium.launch(channel="msedge", headless=True, args=flags)
        # 以实际状态为准。允许硬件加速也可能走软件后端，不能仅凭启动参数下结论。
        session = browser.new_browser_cdp_session()
        features = session.send("SystemInfo.getInfo")["gpu"]["featureStatus"]
        print("Edge", browser.version, "default_gpu=", options.default_gpu,
              "canvas=", features.get("2d_canvas"), "raster=", features.get("rasterization"),
              "compositing=", features.get("gpu_compositing"), flush=True)
        session.detach()
        page = browser.new_page(viewport={"width": 1440, "height": 900}, device_scale_factor=1.5)
        page.route("**/*", lambda r: r.continue_() if r.request.url.startswith(BASE + "/")
                   and "/prompt" not in r.request.url else r.abort())
        page.goto(BASE + "/", wait_until="domcontentloaded")
        page.wait_for_function("""() => Boolean(window.app?.graph && window.app?.canvas
            && window.app?.loadGraphData && window.LiteGraph?.registered_node_types?.EmptyImage)""")
        cases = [(1000, "long")] if options.long_only else [(100, False), (1000, False), (1000, True), (5000, False)]
        for n, cross in cases:
            path = Path(td) / f"{n}-{cross}.json"
            args = ["--long-crossings"] if cross == "long" else (["--crossings"] if cross else [])
            subprocess.run([EXE, "--stress", str(n), *args, "--stress-json", path], check=True)
            doc = json.loads(path.read_text("utf8"))
            # 从生成器原始坐标算适应视图，不受浏览器载入时自动调整控件高度的影响。
            w = max(node["pos"][0] + node["size"][0] for node in doc["nodes"])
            h = max(node["pos"][1] + node["size"][1] + 30 for node in doc["nodes"])
            results = page.evaluate(MEASURE, {"doc": doc, "bounds": [w/2, h/2-30, w, h]})
            print(f"crossings={cross}", json.dumps(results), flush=True)
            if cross == "long" and results["visiblePaths"] < len(doc["links"]) * 0.90:
                raise RuntimeError("未验证原版完整显示交叉连线")
        browser.close()


if __name__ == "__main__":
    main()


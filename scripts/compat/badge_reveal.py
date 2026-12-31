"""仅以合成图在原版画布悬停标签，记录显示路径和分线点，不提交任务。"""
import argparse
import json
from pathlib import Path

from playwright.sync_api import sync_playwright
from compare import BASE, ROOT


def trace(page, doc, link_id, side, scale):
    # 从文字锚点反推标签左右边界。在实际浏览器上移动鼠标，避免直接调用
    # 内部 reveal 接口而跳过遮挡、拾取与状态更新。
    start = page.evaluate("""async ([doc,id,side,z])=>{
        await app.loadGraphData(doc,true,true)
        const c=app.canvas,proto=CanvasRenderingContext2D.prototype,old=proto.fillText
        const label=doc.extra.linkPresentation[id].label??'IMAGE',rects=[]
        c.ds.scale=z; c.ds.offset[0]=750/z-420;c.ds.offset[1]=500/z-70
        c.links_render_mode=LiteGraph.SPLINE_LINK
        try{
            proto.fillText=function(text,x,y,...args){
                if (this.font.includes('11px') && text===label)
                    rects.push([x-6,y-1,this.measureText(text).width+12])
                return old.call(this,text,x,y,...args)
            }
            c.setDirty(true,true);c.draw(true,true)
        }finally{proto.fillText=old}
        const [x,y,w]=rects[side]
        const canvas=c.canvas.getBoundingClientRect()
        return {rects,at:[canvas.x+(x+w/2+c.ds.offset[0])*z,canvas.y+(y+c.ds.offset[1])*z]}
    }""", [doc, link_id, side, scale])
    page.wait_for_timeout(90)
    page.mouse.move(*start["at"], steps=4)
    page.wait_for_timeout(65)
    # 同一采集函数同时检查移入与移出。直连线没有分线点，仅核对圆点
    # 列表会漏报整条路径在鼠标离开后仍然显示的问题。
    inspect = """id=>{
        const c=app.canvas,renderer=c.linkRenderer.pathRenderer,prev=renderer.drawLink
        const paths=[]
        renderer.drawLink=function(ctx,m,h){
            if (Number(m.id)===id)
                paths.push([m.startPoint,...m.controlPoints,m.endPoint].map(p=>[p.x,p.y]))
            return prev.call(this,ctx,m,h)
        }
        try { c.setDirty(true,true); c.draw(true,true) } finally {renderer.drawLink=prev}
        return {paths,marks:[...c._visibleReroutes].map(r=>r.id).sort(),mouse:c.graph_mouse}
    }"""
    data = page.evaluate(inspect, link_id)
    page.mouse.move(1300, 800)
    page.wait_for_timeout(55)
    after = page.evaluate(inspect, link_id)
    assert data["paths"] and len(start["rects"]) == 2, (link_id, side, scale, start, data)
    assert not after["paths"], (link_id, side, scale, after)
    return {"rects": start["rects"], "paths": data["paths"],
            "marks": data["marks"], "after": after["marks"]}


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    group = parser.add_mutually_exclusive_group()
    group.add_argument("--capture", action="store_true", help="首次采集，只写新文件")
    group.add_argument("--high-dpi", action="store_true", help="Edge 默认图形配置，模拟 150% 缩放")
    args = parser.parse_args()
    with sync_playwright() as pw:
        # 默认复测禁用浏览器 GPU。高 DPI 对照保留 Edge 自己的配置，
        # 直接报告浏览器返回的特性状态，不能从启动参数猜测硬件加速已生效。
        flags = ["--disable-background-networking"]
        if not args.high_dpi:
            flags.append("--disable-gpu")
        browser = pw.chromium.launch(channel="msedge", headless=True, args=flags)
        page = browser.new_page(viewport={"width": 1500, "height": 1000},
                                device_scale_factor=1.5 if args.high_dpi else 1)
        info = browser.new_browser_cdp_session().send("SystemInfo.getInfo")["gpu"]["featureStatus"]
        print("badge_edge", "dpr=", page.evaluate("window.devicePixelRatio"),
              "canvas=", info.get("2d_canvas"), "compositing=", info.get("gpu_compositing"), flush=True)
        page.route("**/*", lambda r: r.continue_() if r.request.url.startswith(BASE + "/")
                   and "/prompt" not in r.request.url else r.abort())
        page.goto(BASE + "/", wait_until="domcontentloaded")
        page.wait_for_function("()=>!!window.app?.canvas && !!LiteGraph?.registered_node_types?.EmptyImage")
        result = {}
        count = 0
        for name, edge in (("base", 2), ("branch", 6), ("direct", 3),
                           ("shared", 6), ("first", 2), ("deep", 6)):
            doc = json.loads((ROOT / "examples/link-badges.json").read_text("utf8"))
            if name in ("shared", "deep", "first"):
                del doc["extra"]["linkPresentation"]["6" if name == "first" else "2"]
            if name == "deep":
                # 增加一个被可见和隐藏两条支路共用的中间段。
                points = doc["extra"]["reroutes"]
                points.append({"id": 7, "pos": [372, 100], "parentId": 1, "linkIds": [2, 6]})
                for point in points:
                    if point["id"] in (2, 3):
                        point["parentId"] = 7
            for side in (0, 1):
                for zoom in (.55, .85, 1.35):
                    frame = trace(page, doc, edge, side, zoom)
                    assert result.setdefault(name, frame) == frame, (name, side, zoom, result[name], frame)
                    count += 1
            print("badge_reveal", name, "segments", len(frame["paths"]),
                  "marks", frame["marks"], "leave", frame["after"], flush=True)
        browser.close()
    target = Path(__file__).with_name("badge-reveal.json")
    if args.capture:
        with target.open("x", encoding="utf8") as f:
            json.dump(result, f, indent=2)
            f.write("\n")
    else:
        assert result == json.loads(target.read_text("utf8"))
    print(f"badge_reveal_browser cases={count} geometry=match leave=clear submitted=0")


if __name__ == "__main__":
    main()

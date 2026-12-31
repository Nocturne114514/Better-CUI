"""用原版画布测量边界成员、分组选择、Ctrl 暂停携带内容和 Shift 松手吸附。

仅向隔离服务加载前端。图由合成坐标构造，不打开用户工作流或提交任务。
"""
import argparse
import json
from pathlib import Path
from playwright.sync_api import sync_playwright
from compare import BASE

# 保留独立引用，避免子组进入外框后原版调整 groups 排序影响坐标对照。
START = """({scale})=>{
 const g=app.graph,c=app.canvas
 LiteGraph.alwaysSnapToGrid=false;LiteGraph.CANVAS_GRID_SIZE=10
 c.deselectAll();g.clear();c.ds.scale=scale;const shift=scale===0.5?200:0;c.ds.offset[0]=shift;c.ds.offset[1]=shift
 const groups=[],nodes=[],points=[]
 for(const [x,y,w,h,pin] of [[203,113,600,540],[241,185,470,414],[265,249,382,290],
      [531,313,148,197,true],[780,310,170,110],[801,435,10,97]]) {
   const a=new LiteGraph.LGraphGroup("Example")
   g.add(a);a.setBounds(x,y,w,h);if(pin)a.pin(true)
   groups.push(a)
 }
 // StringConcatenate 的正文高 150，含标题的中心点在 y+60。
 for(const [x,y,pin] of [[281,301],[302,462,true],[703,308],[103,321],[403,593],
      [448,53],[98,165],[713,443],[333,602]]) {
   const a=LiteGraph.createNode('StringConcatenate')
   g.add(a);a.pos=[x,y];a.size=[200,150];if(pin)a.pin(true)
   nodes.push(a)
 }
 for(const pos of [[203,190],[803,190],[810,435],[362,398],[222,653],[195,405]])
   points.push(g.setReroute({pos,linkIds:[]}))
 window.motion={groups,nodes,points}
 c.draw(true,true)
 const rect=c.canvas.getBoundingClientRect()
 return [rect.left+(280+shift)*scale,rect.top+(128+shift)*scale]
}"""
READ = """()=>{
 const {groups,nodes,points}=window.motion
 const selected=[...app.canvas.selectedItems]
 return {groups:groups.map(a=>[...a.pos]),nodes:nodes.map(a=>[...a.pos]),
         points:points.map(a=>[...a.pos]),groupOnly:selected.length===1 && selected[0]===groups[0]}
}"""
INITIAL = """()=>{
 const {groups,nodes,points}=window.motion
 return {groups:groups.map(a=>a.serialize().bounding),nodes:nodes.map(a=>[...a.pos,...a.size]),
         points:points.map(a=>[...a.pos])}
}"""


def capture(page):
    cases = []
    source = None
    # ctrl 的各位从低到高分别表示按下鼠标时、四段移动时是否按住 Ctrl。
    for name, scale, delta, selected, ctrl, grid in [
        ("fresh", 1, [9, 6], False, 0, False),
        ("selected", 1, [9, 6], True, 0, False),
        ("right-grid", 1, [9, 6], False, 0, True),
        ("left-grid", 1, [-9, -6], False, 0, True),
        ("larger-step", 1, [38, 19], False, 0, False),
        ("half", 0.5, [18, 12], False, 0, True),
        ("zoom", 1.25, [-12, -8], True, 0, True),
        ("ctrl-after-down", 1, [9, 6], False, 30, False),
        ("ctrl-mid", 1, [9, 6], False, 12, False),
        ("ctrl-grid", 1, [9, 6], False, 30, True),
        ("ctrl-before-down", 1, [9, 6], False, 31, False),
    ]:
        x,y = page.evaluate(START, dict(scale=scale))
        # 上个分组的浮动工具栏可能正淡出，等命中目标确实是画布再按下。
        page.wait_for_function("([x,y])=>document.elementFromPoint(x,y)===app.canvas.canvas",
                               arg=[x,y],timeout=3000)
        initial = page.evaluate(INITIAL)
        if source is None:
            source = initial
        assert source == initial
        if selected:
            page.mouse.click(x,y)
            page.wait_for_function("()=>app.canvas.selectedItems.has(window.motion.groups[0])",timeout=3000)
            page.evaluate("()=>new Promise(resolve=>requestAnimationFrame(()=>resolve(true)))")
        page.mouse.move(x,y)
        if ctrl & 1:
            page.keyboard.down("Control")
        page.mouse.down()
        frames = []
        for i in range(1,5):
            if bool(ctrl & (1 << i)) != bool(ctrl & (1 << (i-1))):
                (page.keyboard.down if ctrl & (1 << i) else page.keyboard.up)("Control")
            page.mouse.move(x+i*delta[0]*scale,y+i*delta[1]*scale)
            frames.append(page.evaluate(READ))
        if grid:
            page.keyboard.down("Shift")
        page.mouse.up()
        frames.append(page.evaluate(READ))
        if grid:
            page.keyboard.up("Shift")
        if ctrl & 16:
            page.keyboard.up("Control")
        assert all(f["groupOnly"] == (ctrl != 31) for f in frames), name
        cases.append(dict(name=name,scale=scale,delta=delta,selected=selected,ctrl=ctrl,
                          grid=grid,frames=frames))
    return dict(source=source,cases=cases)


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("--write", action="store_true")
    args = parser.parse_args()
    with sync_playwright() as pw:
        browser = pw.chromium.launch(channel="msedge",headless=True,
                                     args=["--disable-gpu","--disable-background-networking"])
        page = browser.new_page(viewport={"width":1600,"height":1050})
        page.route("**/*",lambda r:r.continue_() if r.request.url.startswith(BASE+"/")
                   and "/prompt" not in r.request.url else r.abort())
        page.goto(BASE+"/",wait_until="domcontentloaded")
        page.wait_for_function("()=>Boolean(window.app?.graph && window.LiteGraph?.registered_node_types?.StringConcatenate)")
        page.wait_for_function("()=>app.canvas.canvas.getBoundingClientRect().width>1100")
        data = capture(page)
        browser.close()
    path = Path(__file__).with_suffix(".json")
    if args.write:
        cases = ",\n".join(json.dumps(r) for r in data["cases"])
        path.write_text('{"source":'+json.dumps(data["source"])+',\n"cases":[\n'+cases+'\n]}\n',"utf8")
    expected = json.loads(path.read_text("utf8"))
    assert data["source"] == expected["source"]
    for row, original in zip(data["cases"], expected["cases"], strict=True):
        assert row == original, row["name"]
    print("group_motion_original cases=%d frames=%d submitted=0" %
          (len(data["cases"]),sum(len(row["frames"]) for row in data["cases"])))


if __name__ == "__main__":
    main()

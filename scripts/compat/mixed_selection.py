"""原版合成画布混合选择、移动和删除对照。只在本机测试服务中回放，
不触碰系统剪贴板，不提交任务，也不向浏览器发送本机工作流。
"""
import argparse
import json
from pathlib import Path
from playwright.sync_api import sync_playwright
from compare import BASE

START = """()=>{
 const g=app.graph,c=app.canvas
 LiteGraph.alwaysSnapToGrid=false;LiteGraph.CANVAS_GRID_SIZE=10
 c.deselectAll();g.clear();c.ds.scale=1;c.ds.offset[0]=0;c.ds.offset[1]=0
 const groups=[],nodes=[]
 for(const [x,y,w,h] of [[180,180,300,310],[530,180,300,310],[540,550,270,128]]) {
   const a=new LiteGraph.LGraphGroup("Example");g.add(a);a.setBounds(x,y,w,h);groups.push(a)
 }
 for(const [x,y] of [[210,275],[576,275],[880,335]]) {
   const a=LiteGraph.createNode('StringConcatenate');g.add(a);a.pos=[x,y];a.size=[200,150];nodes.push(a)
 }
 window.probe={groups,nodes}
 c.draw(true,true)
 const r=c.canvas.getBoundingClientRect()
 return [r.left,r.top]
}"""
# 用独立引用区分节点和框，原版按面积重排不应影响比较。
READ = """()=>{
    const {groups,nodes}=window.probe, selected=app.canvas.selectedItems
    const graph=app.graph
    const encode=(items,table)=>items.map(v=>table.includes(v)
        ? [selected.has(v),...v.pos,!!v.flags.pinned,v.mode||0] : null)
    const clip=app.canvas._serializeItems()
    return {groups:encode(groups,graph._groups),nodes:encode(nodes,graph._nodes),
            copy:[clip.groups.length,clip.nodes.length]}
}"""
POINTS = {'A':[227,196], 'B':[580,196], 'C':[580,567], 'a':[275,260], 'b':[639,260],
          'c':[951,320], 'r':[142,142], 's':[491,497], 'p':[187,188], 'q':[466,465], 't':[839,510]}
KEYS = {'all':'Control+a','del':'Delete','pin':'p','mute':'Control+m'}
# 大写为组标题，小写为节点或框选端点。+ 与 ^ 分别是 Shift 和 Ctrl，
# 两个字母表示从第一个点拖到第二个点，! 表示位移 (40,32)。
CASES = ['A ^B ^A','C +A +C','a +B +b +a','A ^b ^a','A B','C ^A +c ^b',
         'a +b +c','all','^rs','^pq','^rt','C ^rs',
         'A +B A!','A ^B B!','A +c c!','A +b A!','A +a A!','a +B A!',
         'A +b pin','a ^B mute','all pin','A +c del','all del','C ^A +b del']


def capture(page, actions):
    x,y = page.evaluate(START)
    # 等待上个选区的浮动按钮消失，避免相邻两组样例合成双击。
    page.wait_for_timeout(350)
    result = []
    for token in actions.split():
        mod = 'Shift' if '+' in token else 'Control' if '^' in token else None
        act = token.strip('^+')
        if mod:
            page.keyboard.down(mod)
        if act in KEYS:
            page.keyboard.press(KEYS[act])
        else:
            px,py = POINTS[act[0]]
            page.wait_for_function("([x,y])=>document.elementFromPoint(x,y)===app.canvas.canvas",
                                   arg=[px+x,py+y],timeout=2500)
            if len(act) == 1:
                page.mouse.click(x+px,y+py)
            else:
                page.mouse.move(x+px,y+py)
                page.mouse.down()
                dx,dy = POINTS.get(act[1],(px+40,py+32))
                page.mouse.move(x+dx,y+dy,steps=4)
                page.mouse.up()
        if mod:
            page.keyboard.up(mod)
        page.wait_for_timeout(60)
        result.append(page.evaluate(READ))
    return result


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("--write",action="store_true")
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
        page.wait_for_timeout(950)
        rows = [dict(actions=a,frames=capture(page,a)) for a in CASES]
        browser.close()
    path = Path(__file__).with_suffix(".json")
    if args.write:
        path.write_text('{"points":'+json.dumps(POINTS)+',"cases":[\n'
                        +',\n'.join(json.dumps(row) for row in rows)+'\n]}\n','utf8')
    expected = json.loads(path.read_text("utf8"))
    assert expected["points"] == POINTS
    for row, other in zip(rows,expected["cases"],strict=True):
        assert row == other, row["actions"]
    print(f"selection cases={len(rows)} frames={sum(len(r['frames']) for r in rows)} submitted=0")


if __name__ == "__main__":
    main()

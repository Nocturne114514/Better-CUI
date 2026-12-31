"""回放原版尺寸命令。只使用合成节点和分组，不提交推理或传入用户文档。"""
import argparse
import json
from pathlib import Path
from playwright.sync_api import sync_playwright
from compare import BASE
from port_layout import TYPES

# 布局在浏览器图对象上建立。输出仅含几何、节点声明和状态，不记录随机种子。
CAPTURE = """async types => {
 const g=app.graph,c=app.canvas,settings=app.ui.settings,cmd=app.extensionManager.command
 const reset=()=>{c.deselectAll();g.clear();c.ds.scale=1;c.ds.offset[0]=0;c.ds.offset[1]=0}
 const node=(type,x,y,w,h,state)=>{
   const n=LiteGraph.createNode(type);g.add(n);n.pos=[x,y];n.size=[w,h]
   if(state==='pinned') n.pin(true)
   if(state==='collapsed') n.collapse()
   if(state==='fixed') n.resizable=false
   return n
 }
 const group=(bounds,pinned=false)=>{
   const item=new LiteGraph.LGraphGroup("Example")
   g.add(item);item.setBounds(...bounds)
   if(pinned)item.pin(true)
   return item
 }
 const take=n=>{
   let s=n.serialize()
   const clean=({name,type,label,localized_name,widget})=>({name,type,label,localized_name,widget:widget?{name:widget.name}:undefined})
   return {id:s.id,type:s.type,pos:[...n.pos],size:[...n.size],flags:s.flags,
       inputs:n.inputs.map(clean),outputs:n.outputs.map(clean),
       // 保留会额外占一行的种子策略，省略随机数和无关值。
       widgets_values:(s.widgets_values||[]).map(v=>['fixed','increment','decrement','randomize'].includes(v)?v:null),resizable:n.resizable}
 }
 reset()
 const mixed=['EmptyImage','StringConcatenate','PreviewImage','KSampler','Reroute','SolidMask','VAEDecode','ImageScale']
 const nodes=mixed.map((k,i)=>node(k,90+120*i,110+i*16,420,360,
     [null,'pinned','collapsed','fixed',null,'collapsed',null,'pinned'][i]))
 c.draw(true,true)
 const compact=nodes.map(take)
 c.selectNodes(nodes);await cmd.execute("Comfy.Canvas.Resize")
 const sizes=nodes.map(n=>Array.from(n.serialize().size))
 const matrix=[]
 for(const collapsed of [false,true]){
   reset()
   const batch=types.map((type,i)=>node(type,40+i*12,80,420,360,collapsed?'collapsed':null))
   c.draw(true,true);c.selectNodes(batch)
   await cmd.execute('Comfy.Canvas.Resize')
   matrix.push(batch.map(n=>[n.type,...n.serialize().size]))
 }
 const cases=[]
 for(const name of ['plain','pinned','nested','empty','boundary','collapsed','point','point-edge','grid','zero','large','new','new-grid','new-point','new-group']){
   reset()
   const padding=name==='zero'?0:name==='large'?100:10
   await settings.setSettingValue("Comfy.GroupSelectedNodes.Padding",padding)
   LiteGraph.alwaysSnapToGrid=name.endsWith('grid')
   LiteGraph.CANVAS_GRID_SIZE=25
   const create=name.startsWith('new')
   const bounds=[0,0,600,500]
   const parent=create?null:group(bounds,name==='pinned')
   let items=[]
   if(name==='nested'||name==='new-group'){
     items.push(group([13,70,344,248]))
     if(!create)group([-1,45,431,232])
   }else if(name==='point'||name==='new-point'||name==='point-edge'){
     const r=g.setReroute({pos:[172.5,85],linkIds:[]})
     items.push(r)
     if(name==='point-edge')for(const pos of [[0,0],[599,499],[600,30],[25,500]])
       g.setReroute({pos,linkIds:[]})
   }else if(name==='boundary'){
     // 中心恰好在各边。右、下边界需要排除。
     for(const [x,y] of [[-100,-35],[500,140],[80,465],[142,96]])
       items.push(node("PreviewImage",x,y,200,100))
   }else if(name!=='empty'){
     items.push(node("EmptyImage",13.5,59.25,221,159,'pinned'))
     items.push(node("PreviewImage",267,320,235,125,name==='collapsed'?'collapsed':null))
     node("EmptyImage",659,118,222,170)
   }
   c.draw(true,true)
   const source={nodes:g._nodes.map(take),groups:g._groups.map(v=>v.serialize()),
       points:[...g.reroutes.values()].map(r=>({id:r.id,pos:[...r.pos]}))}
   const selected=items.map(item=>item.id)
   c.deselectAll();c.selectItems(create?items:[parent])
   await cmd.execute(create?"Comfy.Graph.GroupSelectedNodes":"Comfy.Graph.FitGroupToContents")
   const output=create?g._groups.find(v=>!source.groups.some(x=>x.id===v.id)):parent
   const result=output.serialize().bounding
   cases.push({name,padding,grid:name.endsWith("grid")?25:null,source,selected,result})
 }
 return JSON.parse(JSON.stringify({compact,sizes,matrix,cases}))
}"""


# 真实拖动覆盖三层嵌套、固定子组、跨边框的节点和仅部分重叠的组。
START_DRAG = """()=> {
 const g=app.graph,c=app.canvas
 LiteGraph.alwaysSnapToGrid=false;LiteGraph.CANVAS_GRID_SIZE=10
 c.deselectAll();g.clear();c.ds.scale=1;c.ds.offset[0]=0;c.ds.offset[1]=0
 for(const [x,y,w,h,fixed] of [[203,113,600,540],[241,185,470,414],[265,249,382,290],
       [531,313,148,197,true],[780,310,170,110],[812,550,120,100]]) {
   const a=new LiteGraph.LGraphGroup("Example")
   g.add(a);a.setBounds(x,y,w,h);if(fixed)a.pin(true)
 }
 for(const [x,y,fixed] of [[281,301],[302,462,true],[783,308],[126,321],[403,639]]) {
   const n=LiteGraph.createNode('StringConcatenate')
   g.add(n);n.pos=[x,y];n.size=[200,100];if(fixed)n.pin(true)
 }
 c.draw(true,true)
 const rect=c.canvas.getBoundingClientRect()
 return [rect.left+281,rect.top+128]
}"""
READ_DRAG = """()=>({
 groups:app.graph._groups.map(g=>[...g.pos,...g.size]),
 nodes:app.graph._nodes.map(n=>[...n.pos,...n.size])
})"""


def drag_groups(page):
    rows = []
    for grid in [False, True]:
        x, y = page.evaluate(START_DRAG)
        before = page.evaluate(READ_DRAG)
        page.mouse.move(x,y)
        page.mouse.down()
        if grid:
            page.keyboard.down('Shift')
        page.mouse.move(x+36,y+24,steps=4)
        mid = page.evaluate(READ_DRAG)
        page.mouse.up()
        if grid:
            page.keyboard.up('Shift')
        after = page.evaluate(READ_DRAG)
        assert before != mid
        rows.append(dict(grid=grid,before=before,mid=mid,after=after))
    return rows


def main():
    parser=argparse.ArgumentParser()
    parser.add_argument("--write", action="store_true")
    args=parser.parse_args()
    with sync_playwright() as pw:
        browser=pw.chromium.launch(channel="msedge",headless=True,
                                   args=["--disable-gpu","--disable-background-networking"])
        page=browser.new_page(viewport={"width":1600,"height":1050})
        page.route("**/*", lambda r:r.continue_() if r.request.url.startswith(BASE+"/")
                   and "/prompt" not in r.request.url else r.abort())
        page.goto(BASE+"/",wait_until="domcontentloaded")
        page.wait_for_function("()=>Boolean(window.app?.graph && window.LiteGraph?.registered_node_types?.StringConcatenate)")
        data=page.evaluate(CAPTURE,TYPES)
        data["drags"]=drag_groups(page)
        browser.close()
    path=Path(__file__).with_suffix(".json")
    if args.write:
        rows = [json.dumps(k) + ": [\n" + ",\n".join(json.dumps(r, ensure_ascii=False)
                for r in items) + "\n]" for k, items in data.items()]
        path.write_text("{\n" + ",\n".join(rows) + "\n}\n", "utf8")
    assert data==json.loads(path.read_text("utf8"))
    print("fit_original nodes=%d groups=%d drags=%d submitted=0" % (len(data["sizes"]) + sum(map(len, data['matrix'])),len(data["cases"]),len(data["drags"])))


if __name__=="__main__":
    main()

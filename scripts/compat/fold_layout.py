"""在隔离的原版画布上量取折叠标题。只使用合成文字，不读取用户工作流。
--write 同时刷新字宽、相邻字距和独立的节点位置基线。常规运行仅核对。
"""
import argparse
import json
from pathlib import Path
from playwright.sync_api import sync_playwright
from compare import BASE, ROOT

# 拉丁字母有字偶间距。保留非零的修正量，不能简单累加每个字符的宽度。
# 12 CSS 像素对应 2048 单位。只存数字，不依赖本机安装字体或浏览器进程。
MEASURE = r"""async cases => {
  const g=app.graph, c=app.canvas
  await document.fonts.load('12px Inter')
  g.clear()
  c.ds.scale=1; c.ds.offset[0]=0; c.ds.offset[1]=0
  const n=LiteGraph.createNode("ImageInvert")
  g.add(n)
  n.pos=[80,120]
  if(n.innerFontStyle !== 'normal 12px Inter') throw Error(n.innerFontStyle)
  const ctx=document.createElement('canvas').getContext('2d')
  ctx.font=n.innerFontStyle
  const units=t=>Math.round(ctx.measureText(t).width*2048/12)
  const range=(a,b)=>Array.from({length:b-a+1},(_,i)=>String.fromCodePoint(a+i))
  const latin=[...range(32,126), ...range(160,255), ..."–—‘’“”·…"]
  const chars=new Set([...latin,...range(0x2460,0x2473),..."→←★✓✨😀"])
  const widths=new Map([...chars].map(ch=>[ch,units(ch)]))
  const metrics=Array.from(widths,([ch,w])=>{
    const adjust=[]
    if(latin.includes(ch)) for(const next of new Set(latin)) {
      const delta=units(ch+next)-w-widths.get(next)
      if(delta) adjust.push([next,delta])
    }
    return [ch,w,adjust]
  })
  const rows=cases.map(([title,width])=>{
    n.flags.collapsed=false
    n.size=[width,120]
    if(title!==null) n.title=title
    n.flags.collapsed=true
    c.draw(true,true)
    const local=([x,y])=>[x-n.pos[0],y-n.pos[1]]
    return {type:n.type,title,display:n.getTitle(),width:n.size[0],
      collapsed:n._collapsed_width,input:local(n.getInputPos(0)),output:local(n.getOutputPos(0))}
  })
  return {metrics,rows}
}"""


def gestures(page):
    """拖动折叠节点四条边，并用展开的端口验证同一目的插槽确实接受接线。"""
    workflow = json.loads((ROOT / "examples/gradient.json").read_bytes())
    for x, y, expected in [(0, -15, "move"), (1, -15, "move"), (61, -30, "move"),
                           (61, 0, "pan"), (61, -1, "move"), (95, -15, "move"),
                           (96, -15, "pan"), (97, -15, "pan"), (221, 14, "wire")]:
        start, end = page.evaluate("""async ([d,x,y,folded])=>{
          d.nodes[0].flags.collapsed=folded
          d.nodes[0].title="背景色"
          await app.loadGraphData(d,true,true)
          const c=app.canvas, g=app.graph
          c.ds.scale=1; c.ds.offset[0]=100; c.ds.offset[1]=200
          c.draw(true,true)
          const rect=c.canvas.getBoundingClientRect()
          const at=([px,py])=>[rect.left+100+px,rect.top+200+py]
          const n=g.getNodeById(1)
          if(folded && n._collapsed_width!==96) throw Error("width")
          return [at([x,y]),at(g.getNodeById(5).getInputPos(1))]
        }""", [workflow, x, y, expected != "wire"])
        page.mouse.move(*start)
        page.mouse.down()
        page.mouse.move(*end, steps=6)
        page.mouse.up()
        result = page.evaluate("""()=>{
          const g=app.graph,n=g.getNodeById(1),off=app.canvas.ds.offset
          return [n.pos[0],n.pos[1],off[0]-100,off[1]-200,g.getNodeById(5).inputs[1].link]
        }""")
        dx, dy = end[0] - start[0], end[1] - start[1]
        assert result == {"move": [dx, dy, 0, 0, 3], "pan": [0, 0, dx, dy, 3],
                          "wire": [0, 0, 0, 0, 6]}[expected], (x, y, result)
    print("fold_layout_mouse move=5 pan=3 wire=1 submitted=0")


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("--write", action="store_true")
    args = parser.parse_args()
    # 对照包含超出旧上限、被展开宽度截断以及拉丁字距会改变结果的情况。
    cases = [(None, 230), ("A", 290), ("AVATAR", 255), ("Hello World", 320),
             ("背景色", 230), ("预览 - XL", 345), ("KSampler（高级）", 340),
             ("① VAE · ② CLIP × 1.5", 360), ("中英文混排 “Café”", 400),
             (" ", 270), ("A very long title for a collapsed node", 440),
             ("A very long title for a collapsed node", 142),
             ("office → MASK", 200), ("✨ Layer 1", 210), ("a\tb", 260)]
    with sync_playwright() as pw:
        browser = pw.chromium.launch(channel="msedge", headless=True,
                                     args=["--disable-gpu", "--disable-background-networking"])
        page = browser.new_page(viewport={"width": 1440, "height": 900})
        page.route("**/*", lambda r: r.continue_() if r.request.url.startswith(BASE+"/")
                   and "/prompt" not in r.request.url else r.abort())
        page.goto(BASE+"/", wait_until="domcontentloaded")
        page.wait_for_function("()=>Boolean(window.app?.graph && window.LiteGraph?.registered_node_types?.ImageInvert)")
        result = page.evaluate(MEASURE, cases)
        gestures(page)
        browser.close()
    for path, rows in [(Path(__file__).with_suffix(".json"), result["rows"]),
                       (ROOT / "src/canvas/fold_metrics.json", result["metrics"])]:
        if args.write:
            path.write_text("[\n" + ",\n".join(json.dumps(row, ensure_ascii=False, separators=(",", ":"))
                                                for row in rows) + "\n]\n", "utf8")
        assert rows == json.loads(path.read_text("utf8")), path.name
    print("fold_layout_original nodes=%d glyphs=%d pairs=%d submitted=0" %
          (len(cases), len(result["metrics"]), sum(len(r[2]) for r in result["metrics"])))


if __name__ == "__main__":
    main()

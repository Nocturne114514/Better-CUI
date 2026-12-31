"""用原版画布的真实指针事件记录四角缩放。只使用空白合成节点，不发送任务。"""
import argparse
import json
from pathlib import Path
from playwright.sync_api import sync_playwright
from compare import BASE
from port_layout import TYPES

START = """([type,corner,scale])=>{
 const g=app.graph,c=app.canvas;g.clear();c.ds.scale=scale;c.ds.offset[0]=0;c.ds.offset[1]=0
 const n=LiteGraph.createNode(type);g.add(n);n.pos=[343,277];n.size=[360,350]
 c.draw(true,true)
 const x=corner.includes('W')?347:699,y=corner.includes('N')?251:623
 const rect=c.canvas.getBoundingClientRect()
 return [[rect.left+x*scale,rect.top+y*scale],n.findResizeDirection(x,y),[...n.pos,...n.size],n.computeSize()]
}"""

# 用序列化结果核对最终值，拖动中同时记录可见尺寸。越过最小尺寸再折返
# 可以区分以按下位置为基准和逐帧累加位移的实现。
READ = """()=>{const n=app.graph._nodes[0];return [...n.pos,...n.size]}"""
SAVED = """()=>{const n=app.graph._nodes[0].serialize();return [...n.pos,...n.size]}"""
MINIMUM = """types=>{
  const g=app.graph,c=app.canvas;g.clear();c.ds.scale=1
  return types.map(type=>{
    const n=LiteGraph.createNode(type)
    g.add(n);n.pos=[100,140];c.draw(true,true)
    // 用真实序列化的标签作为输入。只把 computeSize 的输出交给断言。
    const labels=p=>[p.label||null,p.localized_name||null]
    const result=[type,...n.computeSize(),n.inputs.map(labels),n.outputs.map(labels)]
    g.remove(n)
    return result
  })
}"""


def capture(page):
    minimum = page.evaluate(MINIMUM, TYPES)
    rows = []
    for corner in ["NW", "NE", "SW", "SE"]:
        sx = 1 if "W" in corner else -1
        sy = 1 if "N" in corner else -1
        for scale in [0.5, 1, 1.25]:
            for mode in ["free", "grid", "reverse"]:
                start, hit, before, _ = page.evaluate(START, ["StringConcatenate", corner, scale])
                assert hit == corner
                travel = [[37, 23]] if scale == 1 else [[36, 24]]
                if mode == "reverse":
                    travel.insert(0, [260 * sx, 220 * sy])
                if mode == "grid":
                    page.keyboard.down("Shift")
                page.mouse.move(*start)
                page.mouse.down()
                drag = []
                for dx, dy in travel:
                    page.mouse.move(start[0] + scale * dx, start[1] + scale * dy, steps=3)
                    drag.append(page.evaluate(READ))
                page.mouse.up()
                if mode == "grid":
                    page.keyboard.up("Shift")
                saved = page.evaluate(SAVED)
                assert saved == drag[-1] and saved != before, (corner, scale, mode, saved, drag)
                rows.append(dict(corner=corner, scale=scale, mode=mode, before=before,
                                 travel=travel, drag=drag, saved=saved))
    return dict(minimum=minimum, cases=rows)


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("--write", action="store_true")
    args = parser.parse_args()
    with sync_playwright() as pw:
        browser = pw.chromium.launch(channel="msedge", headless=True,
                                     args=["--disable-gpu", "--disable-background-networking"])
        page = browser.new_page(viewport={"width": 1500, "height": 1000})
        page.route("**/*", lambda r: r.continue_() if r.request.url.startswith(BASE+"/")
                   and "/prompt" not in r.request.url else r.abort())
        page.goto(BASE+"/", wait_until="domcontentloaded")
        page.wait_for_function("()=>Boolean(window.app?.graph && window.LiteGraph?.registered_node_types?.StringConcatenate)")
        data = capture(page)
        browser.close()
    path = Path(__file__).with_suffix(".json")
    if args.write:
        groups = [json.dumps(k) + ": [\n" + ",\n".join(json.dumps(r) for r in v) +
                  "\n]" for k, v in data.items()]
        path.write_text("{\n" + ",\n".join(groups) + "\n}\n", "utf8")
    assert data == json.loads(path.read_text("utf8"))
    print("node_resize_original minima=%d drags=%d submitted=0" %
          (len(data["minimum"]), len(data["cases"])))


if __name__ == "__main__":
    main()

"""在隔离的 ComfyUI 前端测试悬空端与遮挡节点的指针优先级。
仅使用仓库合成图和本机页面，不提交工作流。
"""
import json
from compare import BASE, ROOT
from playwright.sync_api import sync_playwright


def exercise(page, data, zoom, cover, distance, reverse=False):
    # 用便签标题遮住整枚线头或只遮住手柄。坐标以线头为原点，输入方向镜像。
    result = page.evaluate("""async ([doc,zoom,cover,reverse]) => {
        await app.loadGraphData(doc,true,true)
        const g=app.graph,c=app.canvas
        const point=g.getReroute(reverse?3:2),[x,y]=point.pos
        const dx=(reverse?point.inputSlot:point.outputSlot).pos[0]-x
        if(cover!==null){
            const note=LiteGraph.createNode("Note")
            note.pos=[reverse?x-cover-145:x+cover,y+15]
            note.size=[145,80]
            g.add(note)
        }
        c.ds.scale=zoom;c.ds.offset[0]=740/zoom-x;c.ds.offset[1]=470/zoom-y
        c.setDirty(true,true)
        const dest=reverse?g.getNodeById(2).getOutputPos(0):g.getNodeById(5).getInputPos(0)
        return {x,y,dx,dest:Array.from(dest)}
    }""", [data, zoom, cover, reverse])
    assert abs(abs(result["dx"]) - 16.65) < 0.01
    x, y = result["x"], result["y"]
    page.wait_for_timeout(230)
    start = 740 + distance * zoom * (-1 if reverse else 1), 470
    dest = 740 + (result["dest"][0]-x)*zoom, 470 + (result["dest"][1]-y)*zoom
    page.mouse.move(*start, steps=8)
    page.wait_for_timeout(120)
    before = page.evaluate("""reverse => {
        const g=app.graph, p=g.getReroute(reverse?3:2),s=reverse?p.inputSlot:p.outputSlot
        const [x,y]=app.canvas.graph_mouse
        const n=g._nodes.find(n=>n.type==="Note")
        return [s.showOutline,s.hovering,n?Array.from(n.pos):null,x,y]
    }""", reverse)
    page.mouse.down()
    page.mouse.move(*dest, steps=12)
    page.mouse.up()
    page.wait_for_timeout(170)
    after = page.evaluate("""reverse => {
        const g=app.graph,p=g.getReroute(reverse?3:2),n=g._nodes.find(n=>n.type==="Note")
        return [g.floatingLinks.size,n?Array.from(n.pos):null,p?Array.from(p.pos):null]
    }""", reverse)
    action = ("wire" if after[0] == 1 else "note" if before[2] != after[1]
              else "point" if after[2] != [x,y] else "other")
    print(f"z={zoom} reverse={reverse} cover={cover} dx={distance} "
          f"outline={before[0]} hover={before[1]} action={action} "
          f"pos={before[3]-x:.2f},{before[4]-y:.2f}",flush=True)
    # 比较用户最终操作和悬停反馈，确保页面相机变换后实际落点仍正确。
    assert abs(before[3] - x - (-distance if reverse else distance)) < .05 and abs(before[4] - y) < .05
    expected = "note" if cover is not None and distance >= cover else (
        "point" if distance <= 10 else "wire" if distance < 26.65 else "other")
    assert action == expected, (action, expected)
    assert before[:2] == [expected != "note", expected == "wire"]
    page.keyboard.press("Escape")
    return action


def main():
    data = json.loads((ROOT / "examples/floating.json").read_text("utf8"))
    with sync_playwright() as pw:
        browser = pw.chromium.launch(channel="msedge", headless=True,
                                     args=["--disable-gpu", "--disable-background-networking"])
        page = browser.new_page(viewport={"width": 1500, "height": 1000})
        page.route("**/*", lambda r: r.continue_() if r.request.url.startswith(BASE + "/") else r.abort())
        page.goto(BASE + "/", wait_until="domcontentloaded")
        page.wait_for_function("""() => Boolean(window.app?.graph && window.app?.graphToPrompt
            && window.LiteGraph?.registered_node_types?.Note
            && window.LiteGraph?.registered_node_types?.EmptyImage)""")
        for z in (1, .55, 2.25):
            for cover, dx in [(None,16.65),(None,8),(None,24),(None,32),(-20,16.65),(14,16.65),(22,16.65)]:
                for reverse in (False,True):
                    exercise(page,data,z,cover,dx,reverse)
        browser.close()
        print("browser_occlusion cases=42 zooms=3 directions=2 actions=match hover=match submitted=0")


if __name__ == "__main__":
    main()

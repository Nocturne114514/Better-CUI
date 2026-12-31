"""核对 ComfyUI H / V 指针模式。只在隔离服务的合成图上操作，
不读取用户文档，不接触系统剪贴板，禁止提交任务与外站请求。
"""
import argparse
import json
from pathlib import Path
from playwright.sync_api import sync_playwright
from mixed_selection import BASE, START, POINTS, KEYS

# 导航时选区与命令是否仍然可用，应由原版输入行为决定。
CASES = ['h a! v a!', 'a h b B r v b', 'h A! v A!', 'h r!', 'h +a!','h ^a!',
         'a h b! v b!', 'a h pin', 'a h mute', 'a h del','h all','h h v v','h a a',
         'h ^a ^b ^a', 'h ^A ^b ^A', 'a h +b', 'a h ^r', 'h ^r!', 'h ^A!', 'h ~a!']
READ = """()=>{
    const c=app.canvas, selected=c.selectedItems
    const state=(items,active)=>items.map(n=>active.includes(n)
        ? [selected.has(n),...n.pos,!!n.flags.pinned,n.mode||0] : null)
    return {hand:c.read_only,offset:[...c.ds.offset],
            copy:[c._serializeItems().groups.length,c._serializeItems().nodes.length],
            nodes:state(probe.nodes,app.graph._nodes),
            groups:state(probe.groups,app.graph._groups)}
}"""


def capture(page, actions):
    page.evaluate('()=>{app.canvas.read_only=false}')
    x, y = page.evaluate(START)
    page.wait_for_timeout(360)
    result = []
    for token in actions.split():
        key = KEYS.get(token, token if token in ('h','v') else None)
        if key:
            page.keyboard.press(key)
        else:
            mod = {'+':'Shift','^':'Control','~':'Alt'}.get(token[0])
            op = token.lstrip('^+~')
            # 坐标跟随相机。平移后仍要点击同一个节点，不能用初始屏幕位置。
            dx, dy = page.evaluate("()=>[...app.canvas.ds.offset]")
            sx, sy = POINTS[op[0]]
            px, py = x + sx + dx, y + sy + dy
            page.wait_for_function("([x,y])=>document.elementFromPoint(x,y)===app.canvas.canvas",
                                   arg=[px,py],timeout=2500)
            if mod:
                page.keyboard.down(mod)
            page.mouse.move(px,py)
            page.mouse.down()
            if op.endswith('!'):
                page.mouse.move(px+40,py+32,steps=4)
            page.mouse.up()
            if mod:
                page.keyboard.up(mod)
        page.wait_for_timeout(70)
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
    print(f"hand cases={len(rows)} frames={sum(len(r['frames']) for r in rows)} submitted=0")


if __name__ == "__main__":
    main()

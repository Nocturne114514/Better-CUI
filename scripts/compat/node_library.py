"""用原版节点库点击、拖动和取消。只允许本机隔离服务，禁用排队和外网。
所有图均在内存中新建，记录中只有合成节点的类型、坐标和选区。
"""
import argparse
import json
from pathlib import Path

from playwright.sync_api import sync_playwright
from compare import BASE

# 相机偏移使用世界坐标。Rust 画布的偏移以屏幕点保存，回放时乘以倍率。
CASES = [
    ('click', 1, 0, 0), ('drag', 1, 0, 0),
    ('click', 0.5, -120, 80), ('drag', 0.5, -120, 80),
    ('click', 1.5, 20, -50), ('drag', 1.5, 20, -50),
    ('cancel', 1, 0, 0)
]
POINT = [870, 465]


def capture(page, kind, scale, x, y):
    page.evaluate("""([scale,x,y])=>{
        const c=app.canvas
        c.deselectAll();app.graph.clear()
        c.ds.scale=scale;c.ds.offset[0]=x;c.ds.offset[1]=y;c.draw(true,true)
    }""", [scale, x, y])
    page.wait_for_timeout(360)
    # 清空图由测试夹具直接调用，先建立空图历史基线。只对第一组核对历史。
    history = kind == 'click' and scale == 1
    if history:
        page.evaluate("()=>{window.hist=app.extensionManager.workflow.activeWorkflow.changeTracker;hist.checkState()}")
    item = page.get_by_text("空图像", exact=True).first
    canvas = page.locator("canvas.lgraphcanvas").first
    pos = {"x": POINT[0], "y": POINT[1]}
    if kind == 'drag':
        item.drag_to(canvas, target_position=pos, timeout=4500)
    else:
        item.click()
        page.wait_for_timeout(150)
        assert page.evaluate("()=>app.graph._nodes.length===0")
        page.mouse.move(*POINT, steps=5)
        if kind == 'cancel':
            page.keyboard.press("Escape")
        canvas.click(position=pos, timeout=4500)
    page.wait_for_timeout(260)
    read = """()=>app.graph._nodes.map(n=>({
        type:n.type, pos:[...n.pos], selected:app.canvas.selectedItems.has(n)
    }))"""
    nodes = page.evaluate(read)
    assert len(nodes) == int(kind != "cancel"), nodes
    row = dict(kind=kind, scale=scale, offset=[x,y], nodes=nodes)
    if history:
        page.evaluate("()=>hist.checkState()")
        for operation in ["undo", "redo"]:
            page.evaluate("(name)=>hist[name]()", operation)
            page.wait_for_timeout(500)
            row[operation] = page.evaluate(read)
        assert not row['undo'] and len(row['redo']) == 1
    return row


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("--write", action="store_true")
    args = parser.parse_args()
    with sync_playwright() as pw:
        browser = pw.chromium.launch(channel="msedge", headless=True,
            args=["--disable-gpu", "--disable-background-networking"])
        page = browser.new_page(viewport={"width":1600, "height":1050}, locale="zh-CN")
        page.route("**/*", lambda r: r.continue_() if r.request.url.startswith(BASE+"/")
                   and "/prompt" not in r.request.url else r.abort())
        page.goto(BASE+"/", wait_until="domcontentloaded")
        page.wait_for_function("()=>Boolean(window.app?.graph && window.LiteGraph?.registered_node_types?.EmptyImage)")
        page.wait_for_function("()=>app.canvas.canvas.getBoundingClientRect().width>1100")
        page.wait_for_timeout(950)
        page.keyboard.press('Escape')
        page.wait_for_timeout(300)
        page.keyboard.press('n')
        field = page.locator("input[placeholder*='节点']:visible")
        field.fill('EmptyImage', timeout=4500)
        page.wait_for_timeout(500)
        rows = [capture(page, *case) for case in CASES]
        browser.close()
    path = Path(__file__).with_suffix(".json")
    data = dict(point=POINT, cases=rows)
    if args.write:
        path.write_text(json.dumps(data, indent=2)+"\n", "utf8")
    assert data == json.loads(path.read_text("utf8"))
    print(f"node_library cases={len(rows)} submitted=0")


if __name__ == "__main__":
    main()

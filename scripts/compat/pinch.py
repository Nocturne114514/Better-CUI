"""原版双指导航对照。仅加载合成图，不向服务提交任务。
与 src/app/relink_probe/pinch.rs 共用坐标和每步仅移动一指的输入顺序。
"""
import json
from playwright.sync_api import sync_playwright
from compare import ROOT, BASE

# 屏幕坐标单位为逻辑像素。视口以倍率和屏幕偏移表示，和 Rust 存储一致。
CASES = [
    ("open", (640, 520), (840, 520), [
        ((590, 520), (840, 520), (1.25, 46.25, 170)),
        ((590, 520), (890, 520), (1.5, -67.5, 100)),
        ((590, 520), (890, 600), (1.55241747, -95.718071, 123.925309)),
        ((590, 600), (890, 600), (1.5, -67.5, 180)),
    ]),
    ("header", (275, 225), (475, 225), [
        ((225, 225), (475, 225), (1.25, 137.5, 243.75)),
        ((225, 225), (525, 225), (1.5, 115, 247.5)),
    ]),
    ("tiny", (650, 530), (654, 530), [
        ((650, 530), (750, 530), (1, 200, 240)),
        ((650, 530), (850, 530), (2, -300, -50)),
    ]),
    ("snap", (650, 530), (850, 530), [
        ((650, 530), (851, 530), (1, 200.497512, 240)),
        ((650, 530), (910, 530), (1.3, 56.146766, 153)),
    ]),
]


def main():
    with sync_playwright() as pw:
        browser = pw.chromium.launch(channel="msedge", headless=True,
                                     args=["--disable-gpu", "--disable-background-networking"])
        page = browser.new_page(viewport={"width": 1440, "height": 900}, has_touch=True)
        page.route("**/*", lambda r: r.continue_() if r.request.url.startswith(BASE + "/")
                   and "/prompt" not in r.request.url else r.abort())
        page.goto(BASE + "/", wait_until="domcontentloaded")
        page.wait_for_function("""() => Boolean(window.app?.graph && window.app?.canvas
            && window.app?.loadGraphData && window.LiteGraph?.registered_node_types?.EmptyImage)""")
        doc = json.loads((ROOT / "examples/gradient.json").read_text("utf8"))
        client = page.context.new_cdp_session(page)

        def event(kind, *points):
            client.send("Input.dispatchTouchEvent", {"type": "touch" + kind,
                "touchPoints": [dict(x=x, y=y, id=i+1) for i, (x, y) in enumerate(points)]})
            page.wait_for_timeout(80)

        def check(expected):
            current = page.evaluate("""() => {
                const {canvas:c,graph:g}=window.app
                const z=c.ds.scale
                return [z,c.ds.offset[0]*z,c.ds.offset[1]*z,...g.getNodeById(1).pos]
            }""")
            assert all(abs(a-b) < 0.001 for a, b in zip(current, expected)), (current, expected)
            return current

        print("Edge", browser.version)
        for name, p, q, moves in CASES:
            # 每次重载一份原始样本，防止上次手势移动的节点影响下次命中位置。
            page.evaluate("""async doc => {
                await window.app.loadGraphData(doc,true,true)
                const c=window.app.canvas
                c.ds.scale=1
                c.ds.offset[0]=200
                c.ds.offset[1]=240
                c.setDirty(true,true)
            }""", doc)
            page.wait_for_timeout(500)
            assert page.evaluate("() => [app.canvas.ds.min_scale,app.canvas.ds.max_scale]") == [0.1, 10]
            check((1, 200, 240, 0, 0))
            event("Start", p)
            event("Start", p, q)
            for a, b, expected in moves:
                event("Move", a, b)
                check(expected)
            event("End")
            page.wait_for_timeout(200)
            final = check(moves[-1][2])
            # 记录原版标题拖动的副作用，Rust 只对照视口并单独验证文档未动。
            if name != "header":
                assert final[3:] == [0, 0]
            print(name, "steps=", len(moves), "view=", final[:3], "node=", final[3:])
        # 固定指针，验证细滚动、离散滚轮与修饰键。每个用例独立重置相机，
        # 直接对照世界锚点 (550, 210) 和屏幕坐标 (750, 450)。
        page.mouse.move(750, 450)

        def reset_zoom(scale):
            page.evaluate("""z => {
                const c = app.canvas
                c.ds.scale = z
                c.ds.offset[0] = 200
                c.ds.offset[1] = 240
                c.setDirty(true, true)
            }""", scale)

        count = 0
        for key in ("", "Control", "Shift"):
            if key:
                page.keyboard.down(key)
            for dx, dy in [(0, -120), (0, -3), (0, -1), (0, 25), (40, 0), (7, -12)]:
                reset_zoom(1)
                page.mouse.wheel(dx, dy)
                page.wait_for_timeout(100)
                z = 1.1 if dy < 0 else (1 / 1.1 if dy > 0 else 1)
                check((z, 750 - 550 * z, 450 - 210 * z))
                count += 1
            if key:
                page.keyboard.up(key)
        for z, dy, target in [(0.05, -1, 0.1), (0.1, 1, 0.1), (0.914, -1, 1),
                              (1.096, 1, 1), (9.9, -1, 10)]:
            reset_zoom(z)
            page.mouse.wheel(0, dy)
            page.wait_for_timeout(100)
            check((target,))
        print(f"wheel_cases={count} limits=5 anchor=match")
        # 无手指接触时只改变视口。核对浏览器实际采用的 CSS 尺寸及像素密度，
        # 防止仅验证了未生效的请求。CDP 模拟无法覆盖实体显示器切换。
        reset_zoom(1.5)
        for width, height, dpi in [
            (1211, 803, 1), (1356, 787, 1), (1168, 822, 1), (1440, 900, 1),
            (1440, 900, 1.25), (1440, 900, 1.5), (1440, 900, 2), (1440, 900, 1),
        ]:
            client.send("Emulation.setDeviceMetricsOverride", {
                "mobile": False, "width": width, "height": height, "deviceScaleFactor": dpi,
            })
            page.wait_for_function("""([w,h,d]) => innerWidth === w && innerHeight === h
                && Math.abs(devicePixelRatio - d) < 0.0001""", arg=[width, height, dpi])
            page.wait_for_timeout(250)
            check((1.5, 300, 360, 0, 0))
        print("resize_cases=4 dpi_cases=4 viewport=match node=unchanged")
        browser.close()


if __name__ == "__main__":
    main()

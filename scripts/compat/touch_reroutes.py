"""用原版 Edge 触点事件对照重叠线头。仅访问回环服务和仓库示例，不排队。
生成的参考结果只包含序列化的拓扑和视口移动量。与 Rust 手势记录分开产生。
"""
import argparse
import json
from pathlib import Path

from playwright.sync_api import sync_playwright
from compare import ROOT, BASE
from floating import signature
from stacked_reroutes import position


def exercise(page, client, doc, mode, zoom, preparation=None, motion=None):
    start, end = position(page, doc, mode, zoom)
    if motion is not None:
        # 仅平移用例替换位移。按下位置仍为原版圆环，其余用例依旧落到真实端口。
        end = [x+d for x, d in zip(start, motion, strict=True)]

    def send(kind, p=None):
        touches = [] if p is None else [dict(x=p[0], y=p[1], id=1)]
        client.send("Input.dispatchTouchEvent", {"type": "touch" + kind, "touchPoints": touches})
        page.wait_for_timeout(34)

    # 等装载后的首帧完成。只有混合输入对照组才会发送鼠标移动。
    page.wait_for_timeout(175)
    camera = "()=>[...app.canvas.ds.offset].map(v=>v*app.canvas.ds.scale)"
    if preparation == 'tap':
        send("Start", start)
        send("End")
        page.wait_for_timeout(410)
    elif preparation == "hover":
        # 混合输入必须等浏览器更新各层手柄，不能把触摸产生的模拟移动算作预先悬停。
        page.mouse.move(*start, steps=4)
        for step in range(5):
            page.mouse.move(start[0], start[1] + 0.1 * (4-step))
        page.wait_for_timeout(160)
    initial = page.evaluate(camera)
    send("Start", start)
    for i in range(1, 5):
        send("Move", [a + (b-a)*i/4 for a, b in zip(start, end)])
    send("End")
    page.wait_for_timeout(110)
    final = page.evaluate(camera)
    actual = page.evaluate("()=>JSON.parse(JSON.stringify(app.graph.serialize()))")
    page.keyboard.press("Escape")
    return dict(topology=signature(actual), delta=[a-b for a, b in zip(final, initial)])


def original(path, same_motion=None):
    trials = json.loads(same_motion.read_text("utf8")) if same_motion else None
    with sync_playwright() as pw:
        browser = pw.chromium.launch(channel="msedge", headless=True,
                                     args=["--disable-gpu", "--disable-background-networking"])
        page = browser.new_page(viewport={"width": 1500, "height": 1000}, has_touch=True)
        page.route("**/*", lambda r: r.continue_() if r.request.url.startswith(BASE+"/")
                   and "/prompt" not in r.request.url else r.abort())
        page.goto(BASE+"/", wait_until="domcontentloaded")
        page.wait_for_function("()=>Boolean(window.app?.graph && window.LiteGraph?.registered_node_types?.EmptyImage)")
        client = page.context.new_cdp_session(page)
        source = (ROOT/"examples/stacked-reroutes.json").read_text("utf8")
        # 首屏还会应用一次默认的适应窗口，不能拿它作坐标基线。
        position(page, json.loads(source), "body", 1)
        page.wait_for_timeout(750)
        records = []
        for first, rotation in [(2, 0), (2, 1), (2, 2), (6, 0), (5, 2)]:
            doc = json.loads(source)
            points = doc["extra"]["reroutes"]
            k = next(i for i, p in enumerate(points) if p["id"] == first)
            points[0], points[k] = points[k], points[0]
            wires = doc["floatingLinks"]
            doc["floatingLinks"] = wires[rotation:] + wires[:rotation]
            for zoom in [0.55, 1, 1.5]:
                for mode in ["body", "left", "right", "drop-left", "drop-right"]:
                    motion = None
                    if trials and mode in ("left", "right"):
                        trial = trials[len(records)]
                        assert (first, rotation, zoom, mode) == (
                            trial["first"], trial["rotation"], trial["zoom"], trial["mode"])
                        motion = trial["motion"]
                    result = exercise(page, client, doc, mode, zoom, motion=motion)
                    result["same_motion"] = motion is not None
                    records.append(dict(first=first, rotation=rotation, zoom=zoom, mode=mode, **result))
                    moved = any(abs(x)>0.01 for x in result["delta"])
                    changed = signature(doc) != result["topology"]
                    print("touch", len(records), first, rotation, zoom, mode, moved, changed, flush=True)
        for mode in ("left", "right"):
            doc = json.loads(source)
            result = exercise(page, client, doc, mode, 1, preparation="tap")
            assert result["topology"] == signature(doc) and abs(result["delta"][0]) > 200
        for mode, winner in (("left", 6), ("right", 4)):
            result = exercise(page, client, doc, mode, 1, preparation="hover")
            pending, _, tails, _ = result["topology"]
            assert len(pending) == 2 and tails[-1][1] == winner and max(map(abs,result["delta"])) < .1
        browser.close()
        path.write_text(json.dumps(records), "utf8")
        print("touch_browser cases=75 tap_first=2 hover_first=2 submitted=0")


def check(path, rust):
    reference = json.loads(path.read_text("utf8"))
    trials = json.loads(rust.read_text("utf8"))
    assert len(trials) == len(reference) == 75
    pan = blocked = 0
    errors = []
    for item, trial in zip(reference, trials, strict=True):
        key = (item["first"], item["rotation"], item["zoom"], item["mode"])
        assert key == (trial["first"], trial["rotation"], trial["zoom"], trial["mode"])
        assert json.loads(json.dumps(signature(trial["after"]))) == item["topology"], key
        if item["mode"] in ("left", "right"):
            # 直接从各自端口取得的位移也必须一致，不能靠输入相同向量掩盖布局偏差。
            assert all(abs(a-b) < 0.1 for a,b in zip(trial["delta"],trial["motion"])), key
            diff = max(abs(a-b) for a,b in zip(trial["delta"],item["delta"],strict=True))
            errors.append(diff)
            assert diff < 0.01, (key, diff)
            pan += 1
        else:
            assert all(abs(x)<0.1 for x in item["delta"] + trial["delta"]), key
            blocked += int(trial["unchanged"])
    assert (pan, blocked) == (30, 6)
    print(f"touch_motion identical={sum(bool(r.get('same_motion')) for r in reference)} max_axis_error={max(errors):.6f}")
    print(f"touch_compare cases={len(trials)} pan={pan} blocked={blocked} topology=match submitted=0")


if __name__ == "__main__":
    parser = argparse.ArgumentParser()
    parser.add_argument("reference", type=Path)
    modes = parser.add_mutually_exclusive_group()
    modes.add_argument("--check", type=Path)
    modes.add_argument("--same-motion", type=Path, help="导入 Rust 端 30 组平移手势的实际位移")
    args = parser.parse_args()
    if args.check:
        check(args.reference, args.check)
    else:
        original(args.reference, args.same_motion)
        if args.same_motion:
            check(args.reference, args.same_motion)

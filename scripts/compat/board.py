"""隔离浏览器只用上游原始控件序列化和合成数据，不请求线上图库。"""
import json
import tempfile
from pathlib import Path
from playwright.sync_api import sync_playwright
from compare import BASE, ROOT, compare, compile_graph


def main():
    with sync_playwright() as pw, tempfile.TemporaryDirectory(dir=ROOT / "target") as td:
        browser = pw.chromium.launch(channel="msedge", headless=True,
                                     args=["--disable-gpu", "--disable-background-networking"])
        page = browser.new_page()
        page.route("**/*", lambda r: r.continue_() if r.request.url.startswith(BASE + "/")
                   and "/prompt" not in r.request.url else r.abort())
        page.goto(BASE + "/", wait_until="domcontentloaded")
        page.wait_for_function("""() => Boolean(window.app?.graph && app?.graphToPrompt
            && window.LiteGraph?.registered_node_types?.DanbooruGalleryNode)""")
        doc = json.loads((ROOT / "examples/board.json").read_text("utf8"))
        node = doc["nodes"][0]
        pair = json.loads(node["widgets_values"][0])["selections"]
        for label, entries in [("pair", pair), ("reverse", pair[::-1]), ("text", [{"prompt": "云层"}]),
                               ("empty", []), ("bypass", pair)]:
            node["widgets_values"][0] = json.dumps({"selections": entries}, ensure_ascii=False)
            node["mode"] = 4 if label == "bypass" else 0
            if label == "bypass":
                # 输出端都有必需消费者。添加上游并给旁路的两种类型接线，验证跨节点溯源。
                source = json.loads(json.dumps(node))
                source.update(id=4, order=0, mode=0, pos=[-520, 0])
                doc["nodes"].append(source)
                doc.update(last_node_id=4, last_link_id=4)
                for slot, kind in enumerate(["IMAGE", "STRING"]):
                    link = slot + 3
                    source["outputs"][slot]["links"] = [link]
                    node["inputs"][slot]["link"] = link
                    doc["links"].append([link, 4, slot, 1, slot, kind])
            api = compare(page, Path(td), "board-" + label, doc)
            if label == "bypass":
                assert "1" not in api and api["2"]["inputs"]["images"] == ["4", 0]
                assert api["3"]["inputs"]["source"] == ["4", 1]
            else:
                inputs = api["1"]["inputs"]
                assert json.loads(inputs["selection_data"])["selections"] == entries
                assert inputs["filter_data"] == node["widgets_values"][1]
                assert api["3"]["inputs"]["source"] == ["1", 1]
        # 原版固定图库没有前端抽取开关。独立构造预期的固定列表，
        # 比较所有执行输入和重存结果，避免用 Rust 的选择结果反推参照。
        sample = json.loads((ROOT / "examples/board-draw.json").read_text("utf8"))
        board = sample["nodes"][0]
        for seed, order in [(42, [1]), (43, [0]), (42, [1, 0])]:
            values = board["widgets_values"]
            values[1:3] = [len(order), seed]
            board["widgets_values_named"].update(seed=seed, random_count=len(order))
            tag = f"board-draw-{seed}-{len(order)}"
            fixed = json.loads((ROOT / "examples/board.json").read_text("utf8"))
            target = fixed["nodes"][0]
            target["title"] = board["title"]
            target["widgets_values"][0] = json.dumps(
                {"selections": [pair[index] for index in order]}, ensure_ascii=False, separators=(",", ":"))
            expected = compare(page, Path(td), tag, fixed)
            actual = compile_graph(sample, Path(td), tag + "-actual")
            assert actual == expected, tag
            print(f"board_draw_browser seed={seed} count={len(order)} fixed_api=match submitted=0", flush=True)
        browser.close()


if __name__ == "__main__":
    main()

"""在缺少定制 MMAudio 插件的原版前端重开 Rust 恢复结果。

默认核对两份恢复结果。--timing 检查拖动时间，--blocks 检查分段、续行和删除。
浏览器只访问隔离服务，不排队，不把用户文件传给浏览器。
"""
import argparse
import json
import re
from playwright.sync_api import sync_playwright
from compare import BASE, ROOT


def verify(page, active):
    original = json.loads((ROOT / "examples/timeline-recovery.json").read_text("utf8"))
    doc = json.loads((ROOT / f"target/draft-example-{active}.json").read_text("utf8"))
    values = original["nodes"][0]["widgets_values"]
    # 限制输入为测试图，避免把无关节点或本机文稿当成合成例子。
    assert [n["type"] for n in doc["nodes"]] == ["MMAudioTimelineSampler", "Note"]
    assert doc["nodes"][0]["widgets_values"] == [24, values[active], 42, "fixed", 20, 4.5]
    assert doc["nodes"][1]["widgets_values"] == [values[1 - active]]
    for iteration in range(2):
        result = page.evaluate("""async doc => {
            await window.app.loadGraphData(doc, true, true);
            const {workflow, output} = await window.app.graphToPrompt();
            const missing = !window.LiteGraph.registered_node_types.MMAudioTimelineSampler;
            return JSON.parse(JSON.stringify({workflow, output, missing}));
        }""", doc)
        assert result["missing"], "请使用未注册该自定义节点的隔离服务"
        doc = result["workflow"]
        index = {n["type"]: n for n in doc["nodes"]}
        note = index["Note"]
        assert note["widgets_values"][0] == values[1 - active], "便签内容改变"
        assert str(note["id"]) not in result["output"], "便签进入执行图"
        assert index["MMAudioTimelineSampler"]["widgets_values"] == [
            24, values[active], 42, "fixed", 20, 4.5
        ], "缺失节点重存时参数改变"
        print(f"timeline_browser active={active} iteration={iteration + 1} "
              "missing=true note=match values=match note_excluded=yes submitted=0")


def verify_timing(page, blocks=False):
    """读取 Rust 手势测试实际保存的 JSON，两轮原版重存检查非目标字段。"""
    filename = "cueqa-blocks.json" if blocks else "audio-timing-example.json"
    doc = json.loads((ROOT / "target" / filename).read_text("utf8"))
    expected = json.loads((ROOT / "examples/timeline-recovery.json").read_text("utf8"))
    node = expected["nodes"][0]
    body = doc["nodes"][0]["widgets_values"][1]
    # 两种样例都要逐字段核对整个文档后才允许送入隔离浏览器。时段增删后的
    # 预期文本独立构造，尤其要保留下一段时间重叠、换行、缩进和旧稿。
    if blocks:
        lines = "1-2: 近处雨滴\n  金属棚顶：左右交替\n2-3: 近处雨滴\n  金属棚顶：左右交替\n"
        wanted = node["widgets_values"][1].replace("1-4:", lines + "1-4:", 1)
    else:
        cue = re.fullmatch(r"([0-9.]+)-([0-9.]+): 远处响起汽笛", body.splitlines()[1])
        assert cue and 1 < float(cue[1]) < float(cue[2]) and float(cue[2]) > 4
        wanted = node["widgets_values"][1].replace("1-4:", f"{cue[1]}-{cue[2]}:")
    node["widgets_values"][1] = node["widgets_values_named"]["timeline"] = wanted
    if doc != expected:
        raise ValueError('时段样例与预期不一致，未提交浏览器')
    for iteration in range(2):
        doc = page.evaluate("""async doc => {
            if (window.LiteGraph.registered_node_types.MMAudioTimelineSampler)
                throw Error('expected an unregistered sampler');
            await window.app.loadGraphData(doc, true, true);
            return JSON.parse(JSON.stringify((await window.app.graphToPrompt()).workflow));
        }""", doc)
        (saved,) = doc["nodes"]
        assert saved["type"] == node["type"]
        assert saved["widgets_values"] == node["widgets_values"]
        named = saved.get("widgets_values_named")
        if named is not None:
            assert named == node["widgets_values_named"]
        print(f"timing_browser iteration={iteration + 1} values=match "
              f"named={'match' if named is not None else 'omitted'} submitted=0 blocks={blocks}")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    select = parser.add_mutually_exclusive_group()
    select.add_argument("--timing", action="store_true")
    select.add_argument("--blocks", action="store_true")
    args = parser.parse_args()
    with sync_playwright() as pw:
        browser = pw.chromium.launch(channel="msedge", headless=True,
                                     args=["--disable-gpu", "--disable-background-networking"])
        page = browser.new_page()
        page.route("**/*", lambda r: r.continue_() if r.request.url.startswith(BASE + "/") and "/prompt" not in r.request.url else r.abort())
        page.goto(BASE + "/", wait_until="domcontentloaded")
        page.wait_for_function("""() => Boolean(window.app?.graph && window.app?.graphToPrompt
            && window.LiteGraph?.registered_node_types?.Note
            && window.LiteGraph?.registered_node_types?.EmptyImage)""")
        if args.timing or args.blocks:
            verify_timing(page, args.blocks)
        else:
            for active in (0, 1):
                verify(page, active)
        browser.close()


if __name__ == "__main__":
    main()

"""加载经哈希核实的 DaSiWa 前端，在原版和 Rust 分别编译无模型示例，不排队。"""
from copy import deepcopy
import json
import tempfile
from pathlib import Path
from playwright.sync_api import sync_playwright
from compare import ROOT, BASE, compare


def main():
    with sync_playwright() as pw, tempfile.TemporaryDirectory(dir=ROOT / "target") as td:
        browser = pw.chromium.launch(channel="msedge", headless=True,
                                     args=["--disable-gpu", "--disable-background-networking"])
        page = browser.new_page()
        page.route("**/*", lambda r: r.continue_() if r.request.url.startswith(BASE + "/") else r.abort())
        page.goto(BASE + "/", wait_until="domcontentloaded")
        page.wait_for_function("""() => Boolean(window.app?.graph && app.__dasiwaNodeStatusSwitchGraphToPromptPatched
            && window.LiteGraph?.registered_node_types?.DaSiWa_NodeStatusSwitch)""")
        folder = Path(td)
        doc = json.loads((ROOT / "examples/status-switch.json").read_text("utf8"))
        for enabled in [False, True]:
            for positive in [True, False]:
                doc["nodes"][2]["widgets_values"] = [enabled, str(positive).lower() + " → active", "bypass"]
                output = compare(page, folder, f"switch-{enabled}-{positive}", doc)
                assert ("2" in output) == (enabled == positive)
                assert "3" not in output
        # 实际触发插件的连线回调，确认空槽增长和缩减均不碰第一个目标。
        slots = page.evaluate("""async () => {
            const g=app.graph, n=g.getNodeById(3), src=g.getNodeById(1)
            const frame=()=>new Promise(r=>requestAnimationFrame(()=>requestAnimationFrame(r)))
            const ports=()=>n.inputs.filter(p=>p.name.startsWith("target_")).map(p=>p.name)
            await frame()
            const start=ports()
            src.connect(0,n,n.findInputSlot("target_02"))
            await frame()
            const joined=ports()
            n.disconnectInput(n.findInputSlot("target_02"))
            await frame()
            return [start,joined,ports()]
        }""")
        assert [len(v) for v in slots] == [2, 3, 2], slots
        print("switch_slots=2,3,2")
        for enabled in ["false", "true"]:
            packed = json.loads((ROOT / f"target/switch-packed-{enabled}.json").read_text("utf8"))
            output = compare(page, folder, f"switch-packed-{enabled}", packed)
            assert any(n["class_type"] == "ImageInvert" for n in output.values()) == (enabled == "true")
        # 独立的预览路径让被禁用目标没有必填下游。对照另一个开关提供
        # enabled_out 的情况，确保级联传递原始值，且不向后端发送控制线。
        chain = deepcopy(doc)
        image, invert, switch, preview = chain["nodes"]
        image["outputs"][0]["links"] = [1, 2]
        invert["outputs"][0]["links"] = [3]
        chain["links"][1][1] = 1
        parent = deepcopy(switch)
        parent["id"] = 5
        parent["inputs"] = parent["inputs"][:4]
        parent["inputs"][3]["link"] = None
        parent["outputs"][0]["links"] = [4]
        parent["widgets_values"] = [False, "false → active", "bypass"]
        chain["nodes"].append(parent)
        switch["inputs"][0]["link"] = 4
        switch["widgets_values"] = [True, "true → active", "mute"]
        chain["links"].append([4, 5, 0, 3, 0, "BOOLEAN"])
        chain["last_link_id"] = 4
        for enabled in [False, True]:
            parent["widgets_values"][0] = enabled
            output = compare(page, folder, f"switch-chain-{enabled}", chain)
            assert ("2" in output) == enabled and "5" not in output and "3" not in output
        browser.close()


if __name__ == "__main__":
    main()

"""以合成图核对 MMAudio 原版控件、执行图和浏览器重存，不提交或加载模型。"""
import json
import tempfile
from pathlib import Path
from playwright.sync_api import sync_playwright
from compare import BASE, ROOT, compare


def run():
    with sync_playwright() as pw, tempfile.TemporaryDirectory(dir=ROOT / "target") as temp:
        browser = pw.chromium.launch(channel="msedge", headless=True,
                                     args=["--disable-gpu", "--disable-background-networking"])
        page = browser.new_page()
        page.route("**/*", lambda route: route.continue_()
                   if route.request.url.startswith(BASE + "/") and "/prompt" not in route.request.url
                   else route.abort())
        page.goto(BASE + "/", wait_until="domcontentloaded")
        page.wait_for_function("() => !!window.app?.graph && !!window.LiteGraph?.registered_node_types?.MMAudioSampler")
        schema = json.loads((ROOT / "src/mmaudio.json").read_text("utf8"))
        actual = page.evaluate("""classes=>Object.fromEntries(classes.map(k=>{
            const n=LiteGraph.createNode(k);
            return [k,[n.title,n.inputs.map(p=>p.name),n.widgets.map(w=>[w.name,w.value])]];
        }))""", list(schema))
        # 同时检查新建节点和浏览器重存场景。空模型目录会保留 null。
        defaults = json.loads((ROOT / "target/mmaudio-defaults.json").read_text("utf8"))
        assert defaults == actual, [k for k in defaults if defaults[k] != actual.get(k)]
        print(f"mmaudio_defaults classes={len(actual)} widgets={sum(len(v[2]) for v in actual.values())} matched")
        for case in ("base", "edited", "unwired", "linked"):
            path = ROOT / ("examples/mmaudio.json" if case == "base" else f"target/mmaudio-{case}.json")
            doc = json.loads(path.read_text("utf8"))
            result = compare(page, Path(temp), "mmaudio_" + case, doc)
            f = result["3"]["inputs"]
            s = result["5"]["inputs"]
            assert "control_after_generate" not in s
            assert s["seed"] == (512 if case == "edited" else 73)
            if case == "unwired":
                assert "images" not in s and "bigvgan_vocoder_model" not in f
            else:
                assert s["images"] == ["4", 0] and f["bigvgan_vocoder_model"] == ["2", 0]
            if case == "linked":
                assert s["prompt"] == ["7", 0] and s["negative_prompt"] == "speech, music, clipping"
            if case == "edited":
                assert f["mode"] == "16k" and s["mask_away_clip"] and not s["force_offload"]
                assert s["negative_prompt"] == "近距离对白" and s["prompt"] == "风声\n树叶"
        browser.close()


if __name__ == "__main__":
    run()


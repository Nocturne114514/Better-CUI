"""让原版前端直接修改同一实例控件，再用 Rust 回读原版的保存文件。
仅使用合成工作流和本机隔离服务，拦截浏览器的排队请求。
"""
import json
import os
import subprocess
import tempfile
from pathlib import Path

from playwright.sync_api import sync_playwright

from compare import BASE, ROOT, compare


def verify():
    with sync_playwright() as pw, tempfile.TemporaryDirectory(dir=ROOT / "target") as tmp:
        browser = pw.chromium.launch(channel="msedge", headless=True,
                                     args=["--disable-gpu", "--disable-background-networking"])
        page = browser.new_page()
        page.route("**/*", lambda r: r.continue_() if r.request.url.startswith(BASE + "/")
                   and "/prompt" not in r.request.url else r.abort())
        page.goto(BASE + "/", wait_until="domcontentloaded")
        page.wait_for_function("() => !!window.app?.canvas && !!LiteGraph?.registered_node_types?.ImageScaleBy")
        src = json.loads((ROOT / "examples/bindings.json").read_text("utf8"))
        tmp_path = Path(tmp)
        before = compare(page, tmp_path, "bindings", src)
        assert before["8:7"]["inputs"]["upscale_method"] == "bilinear"
        native = page.evaluate("""async d=>{
            await app.loadGraphData(d,true,true)
            const n=app.graph.getNodeById(8)
            const w=n.widgets.find(w=>w.name==="upscale_method")
            if (!w || !w.options.values.includes("lanczos")) throw Error("missing promoted choices")
            w.value="lanczos"
            w.callback?.(w.value)
            await new Promise(r=>requestAnimationFrame(r))
            return JSON.parse(JSON.stringify(await app.graphToPrompt()))
        }""", src)
        assert native["output"]["8:7"]["inputs"]["upscale_method"] == "lanczos"
        assert compare(page, tmp_path, "binding-edited", native["workflow"]) == native["output"]
        # 只接受本次测试真实点击并保存的结果，避免手工拼出的期望值掩盖写回错位。
        env = {**os.environ, "BETTER_CUI_TEST_SERVER": BASE, "BETTER_CUI_BINDING_CASES": tmp}
        env.pop("BETTER_CUI_TEXT_WORKFLOWS", None)
        subprocess.run(["cargo", "test", "--release", "--locked", "binding_local_and_live"],
                       cwd=ROOT, env=env, check=True)
        edited = json.loads((tmp_path / "selected.json").read_text("utf8"))
        assert compare(page, tmp_path, "binding-rust", edited) == native["output"]
        print("binding_browser instance=8 choices=match edited=lanczos prompt=match")
        browser.close()


if __name__ == "__main__":
    verify()

"""只回放内置分镜和色卡。先由 Rust 测试在隔离后端执行，再由 Edge 核对 API。
不接收外部工作流路径，不向浏览器传递用户文件。
"""
import json
import os
from pathlib import Path
import subprocess
import tempfile

from playwright.sync_api import sync_playwright
from compare import BASE, ROOT, compare


def main():
    binary = os.environ.get("BETTER_CUI_TEST_EXE")
    command = [binary] if binary else ["cargo", "test", "--release", "--locked", "--features", "metrics", "--"]
    with tempfile.TemporaryDirectory(dir=ROOT / "target") as folder:
        tmp = Path(folder)
        path = tmp / "copy.json"
        env = {**os.environ, "BETTER_CUI_TEST_SERVER": BASE, "BETTER_CUI_STORY_COPY": str(path)}
        env.pop("BETTER_CUI_STORY_PREVIEW", None)
        subprocess.run([*command, "--ignored", "--nocapture", "portable_story_run"],
                       env=env, cwd=ROOT, check=True)
        doc = json.loads(path.read_text("utf8"))
        assert all(n["type"] != "MossJSONPage" for n in doc["nodes"])
        with sync_playwright() as pw:
            browser = pw.chromium.launch(channel="msedge", headless=True,
                                         args=["--disable-gpu", "--disable-background-networking"])
            page = browser.new_page()
            page.route("**/*", lambda r: r.continue_() if r.request.url.startswith(BASE + "/")
                       and "/prompt" not in r.request.url else r.abort())
            page.goto(BASE + "/", wait_until="domcontentloaded")
            page.wait_for_function("()=>!!window.app?.canvas && !!LiteGraph?.registered_node_types?.PrimitiveInt")
            compare(page, tmp, "story-copy", doc)
            controls = page.evaluate("""()=>app.graph.nodes.filter(n=>n.type==='PrimitiveInt')
                .map(n=>[n.widgets[0].value,n.widgets[1].value])""")
            assert sorted(controls) == [[n, "fixed"] for n in [24,42,64,128]], controls
            print("story_copy_native integer_controls=4 fixed=4")
            browser.close()


if __name__ == "__main__":
    main()

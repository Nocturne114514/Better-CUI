"""在隔离服务核对模型路径替换。Rust 在两张合成图上加载微型 LoRA，
浏览器只比较原版首次导出、重存重开和 Rust 输出，不提交或读取个人工作流。
"""
import json
import os
from pathlib import Path
import subprocess
import tempfile

from playwright.sync_api import sync_playwright
from compare import BASE, ROOT, compare


def main():
    assert BASE == "http://127.0.0.1:18189"
    with tempfile.TemporaryDirectory(dir=ROOT / "target") as folder:
        env = dict(os.environ, BETTER_CUI_COMPAT_SERVER=BASE, BETTER_CUI_PATH_EXPORT=folder)
        subprocess.run(["cargo", "test", "--release", "--locked", "--features", "metrics",
                        "compat_upstream_fixture_model_paths", "--", "--ignored", "--nocapture"],
                       env=env, cwd=ROOT, check=True)
        with sync_playwright() as pw:
            browser = pw.chromium.launch(channel="msedge", headless=True,
                                         args=["--disable-gpu", "--disable-background-networking"])
            page = browser.new_page()
            page.route("**/*", lambda r: r.continue_() if r.request.url.startswith(BASE + "/")
                       and "/prompt" not in r.request.url else r.abort())
            page.goto(BASE + "/", wait_until="domcontentloaded")
            page.wait_for_function("""() => !!window.app?.canvas &&
                !!window.LiteGraph?.registered_node_types?.LoraLoaderModelOnly &&
                !!LiteGraph.registered_node_types.BCUI_UnitModel""")
            for name in ["direct", "promoted"]:
                doc = json.loads((Path(folder) / (name + ".json")).read_text("utf8"))
                api = compare(page, Path(folder), f"paths-{name}", doc)
                [(node, value)] = [(k, v["inputs"]) for k, v in api.items()
                                   if v["class_type"] == "LoraLoaderModelOnly"]
                assert (":" in node) == (name == "promoted")
                assert value["lora_name"].replace("\\", "/") == "Studio/蓝色 #2.safetensors"
                assert value["strength_model"] == 1.0
                print(f"model_paths_browser scope={name} name=match strength=match")
            browser.close()


if __name__ == "__main__":
    main()

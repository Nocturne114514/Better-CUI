"""仅比较合成图的序列化结果。浏览器不执行图，不申请桌面通知权限。"""
import json
import tempfile
from pathlib import Path
from playwright.sync_api import sync_playwright
from compare import BASE, ROOT, compare


def main():
    with sync_playwright() as pw, tempfile.TemporaryDirectory(dir=ROOT / "target") as td:
        browser = pw.chromium.launch(channel="msedge", headless=True,
                                     args=["--disable-gpu", "--disable-background-networking"])
        page = browser.new_page()
        page.route("**/*", lambda r: r.continue_() if r.request.url.startswith(BASE + "/") else r.abort())
        page.goto(BASE + "/", wait_until="domcontentloaded")
        page.wait_for_function("""() => Boolean(window.app?.graph && app?.graphToPrompt
            && window.LiteGraph?.registered_node_types?.['Save Image (LoraManager)'])""")
        folder = Path(td)
        doc = json.loads((ROOT / "examples/save.json").read_text("utf8"))
        for fmt in ("png", "jpeg", "webp"):
            doc["nodes"][5]["widgets_values"][1] = fmt
            api = compare(page, folder, "save-" + fmt, doc)
            prefix = api["6"]["inputs"]["filename_prefix"]
            assert "%date:" not in prefix and prefix.endswith("-768-%batch_num%")
            # 在浏览器内触发原插件的格式切换，再核对隐藏状态而非只检查文件值。
            visible = page.evaluate("""format=>{
                const n=app.graph.getNodeById(6)
                const f=n.widgets.find(w=>w.name==="file_format")
                f.value=format
                f.callback?.(format)
                return n.widgets.filter(w=>!w.hidden&&['webp_method','jpeg_subsampling'].includes(w.name)).map(w=>w.name)
            }""", fmt)
            assert visible == {"png": [], "jpeg": ["jpeg_subsampling"], "webp": ["webp_method"]}[fmt], visible
            print("format", fmt, "visible", visible)
        # 核心节点及插件使用相同的标题查找和清理规则。保留后端占位符。
        for kind in ["Save Image (LoraManager)", "SaveImage"]:
            graph = json.loads((ROOT / "examples/save.json").read_text("utf8"))
            graph["nodes"][0]["title"] = "按标题"
            graph["nodes"][1]["properties"]["Node name for S&R"] = "按别名"
            save = graph["nodes"][5]
            save["widgets_values"][0] = "图/%按标题.width%_%按别名.height%_%width%_%height%_%date:yy-M-dd%_%missing.name%"
            if kind == "SaveImage":
                graph["nodes"].pop()
                graph["links"].pop()
                save.update(type=kind, inputs=save["inputs"][:2], outputs=[], widgets_values=save["widgets_values"][:1])
            api = compare(page, folder, "save-alias-" + kind, graph)
            assert api["6"]["inputs"]["filename_prefix"].startswith("图/768_512_%width%_%height%_")
        browser.close()


if __name__ == "__main__":
    main()

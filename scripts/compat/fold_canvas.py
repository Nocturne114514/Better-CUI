"""仅供 fold_layout_local 经管道调用。空白页不加载 ComfyUI 或用户脚本。
字库直接取自本机验证环境。禁止页面联网，不保存标题，只返回宽度数组。
"""
import base64
import json
from pathlib import Path
import sys
from playwright.sync_api import sync_playwright


def main():
    font = Path("target/test-venv/Lib/site-packages/comfyui_frontend_package/static/fonts/inter-latin-normal.woff2")
    with sync_playwright() as pw:
        browser = pw.chromium.launch(channel="msedge", headless=True,
                                     args=["--disable-gpu", "--disable-background-networking"])
        page = browser.new_page(offline=True, service_workers="block")
        page.route("**/*", lambda r: r.abort())
        page.evaluate("""async encoded => {
            const bytes=Uint8Array.from(atob(encoded), c=>c.charCodeAt(0))
            const face=new FontFace("Inter",bytes,{weight:"100 900"})
            document.fonts.add(await face.load())
        }""", base64.b64encode(font.read_bytes()).decode("ascii"))
        widths = page.evaluate("""rows => {
            const ctx=document.createElement("canvas").getContext("2d")
            ctx.font="12px Inter"
            return rows.map(([s,w])=>Math.min(w,ctx.measureText(s).width+60)||80)
        }""", json.load(sys.stdin))
        browser.close()
    json.dump(widths, sys.stdout)


if __name__ == "__main__":
    main()

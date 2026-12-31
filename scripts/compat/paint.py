"""专用本机服务的分层 PNG 双向测试。只载入 Rust 集成测试创建的合成图。
通过已安装前端自己的入口打开遮罩编辑器，读取真实画布，再按原版保存按钮。
"""
import base64
import io
import json
from PIL import Image, ImageChops
from playwright.sync_api import sync_playwright
from compare import BASE, ROOT


def check_transforms(page):
    """逐个点击前端真实按钮，比较 Rust 导出与原版三层合成。所有输入均来自本轮测试。"""
    def canvases():
        urls = page.evaluate("""()=>Array.from(document.querySelectorAll(
            "#maskEditorCanvasContainer canvas")).slice(0,3).map(c=>c.toDataURL())""")
        return [Image.open(io.BytesIO(base64.b64decode(url.split(",")[1]))).convert("RGBA")
                for url in urls]

    # 左右各转一次、连续两次同轴镜像，最后应逐层回到初始图。
    original = canvases()
    operations = ["向右旋转", "向左旋转", "水平翻转", "水平翻转", "垂直翻转", "垂直翻转"]
    for step, title in enumerate(operations):
        page.locator(f'button[title="{title}"]').click()
        base, paint, mask = canvases()
        combined = Image.alpha_composite(base, paint)
        combined.putalpha(mask.getchannel("A").point(lambda a: 255-a))
        with Image.open(ROOT / f"target/pen-transform-{step}.png") as saved:
            assert combined.size == saved.size
            worst = max(hi for _, hi in ImageChops.difference(combined, saved).getextrema())
            assert worst <= 1, (step, worst)
    assert all(a.tobytes() == b.tobytes() for a, b in zip(original, canvases()))
    print("browser_orientations=6 pixels=196608 max_delta<=1 three_layers_restored=yes", flush=True)


def main():
    path = ROOT / "target/compat-paint.json"
    doc = json.loads(path.read_text("utf8"))
    name = doc["nodes"][0]["widgets_values"][0]
    assert name.startswith("clipspace-painted-masked-")
    assets = ROOT / "target/test-venv/Lib/site-packages/comfyui_frontend_package/static/assets"
    # 隔离环境内固定的前端 1.58.5 将 useMaskEditor 导出为 t。直接调用它以消除菜单语言差异。
    module, = assets.glob("useMaskEditor-*.js")
    with sync_playwright() as pw:
        browser = pw.chromium.launch(channel="msedge", headless=True,
                                    args=["--disable-gpu", "--disable-background-networking"])
        page = browser.new_page(viewport={"width": 1440, "height": 900})
        page.route("**/*", lambda r: r.continue_() if r.request.url.startswith(BASE + "/") else r.abort())
        page.goto(BASE + "/", wait_until="domcontentloaded")
        page.wait_for_function("() => Boolean(window.app?.graph && window.LiteGraph?.registered_node_types?.LoadImage)")
        page.evaluate("""async ([doc,asset,name])=>{
            await app.loadGraphData(doc,true,true)
            const n=app.graph.getNodeById(1)
            const image=new Image()
            image.src="/view?type=input&filename="+encodeURIComponent(name)
            await image.decode()
            n.imgs=[image]
            const editor=await import("/assets/"+asset)
            editor.t().openMaskEditor(n)
        }""", [doc,module.name,name])
        page.wait_for_function("""()=>{
            const c=document.querySelectorAll("#maskEditorCanvasContainer canvas")
            return c.length>=3 && c[1].width===256 &&
                c[1].getContext("2d").getImageData(32,64,1,1).data[3]===255
        }""")
        pixels = page.evaluate("""()=>{
            const c=[...document.querySelectorAll("#maskEditorCanvasContainer canvas")]
            const pixel=(layer,x)=>Array.from(c[layer].getContext("2d").getImageData(x,64,1,1).data)
            return [pixel(0,32),pixel(1,32),pixel(2,32),pixel(1,128),pixel(2,128)]
        }""")
        print("browser_layers",pixels,flush=True)
        assert pixels[0] == [32,128,179,255]
        assert pixels[1] == [255,76,82,255]
        assert pixels[2][3] == 223 and pixels[3][3] == 0 and pixels[4][3] == 255
        check_transforms(page)
        # 标记一块原先透明的彩绘区域，检查保存后 Rust 能单独擦去新颜色。
        page.evaluate("""()=>{
            const paint=document.querySelectorAll("#maskEditorCanvasContainer canvas")[1].getContext("2d")
            paint.fillStyle="rgb(15,205,118)"
            paint.fillRect(188,48,32,32)
        }""")
        page.locator("button:has(i.pi-check)").filter(visible=True).last.click()
        page.wait_for_function("""old=>{
            const name=app.graph.getNodeById(1).widgets.find(w=>w.name==="image").value
            return name.startsWith("clipspace-painted-masked-") && !name.startsWith(old)
        }""",arg=name)
        saved=page.evaluate("async ()=>JSON.parse(JSON.stringify((await app.graphToPrompt()).workflow))")
        (ROOT/"target/compat-paint-return.json").write_text(json.dumps(saved,ensure_ascii=False),"utf8")
        browser.close()
        print("browser_layer_save=ok")


if __name__ == "__main__":
    main()


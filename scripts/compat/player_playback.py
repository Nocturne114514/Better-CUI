"""在原版前端的 Vue 上下文中挂载音频预览控件，读取媒体元素的实际状态。"""
import base64
import io
import json
import wave
from pathlib import Path
from tempfile import TemporaryDirectory

from playwright.sync_api import sync_playwright
from node_stars import ROOT, URL, check


def component(page):
    # 在固定的前端包里定位组件和 Vue 导出，不复制组件的事件处理逻辑。
    assets = ROOT / "target/test-venv/Lib/site-packages/comfyui_frontend_package/static/assets"
    vue, = assets.glob("vendor-vue-core-*.js")
    audio, = [p for p in assets.glob("AudioPreviewPlayer-*.js") if "as default" in p.read_text("utf8")]
    # 有效的合成音轨让浏览器真实推进 currentTime。无需下载或访问用户文件。
    with io.BytesIO() as data:
        with wave.open(data, 'wb') as wav:
            wav.setparams((1, 2, 8000, 0, 'NONE', 'NONE'))
            wav.writeframes(bytes(24 * 8000 * 2))
        audio_data = base64.b64encode(data.getvalue()).decode('ascii')
    page.evaluate("""async ([vue, component, data])=>{
        const {J:h, v:render}=await import("/assets/"+vue)
        const {default:Audio}=await import("/assets/"+component)
        const root=document.createElement("div")
        root.id="test-audio"
        root.style.cssText="position:fixed;top:60px;left:60px;width:610px;z-index:9999"
        document.body.appendChild(root)
        const node=h(Audio,{modelValue:URL.createObjectURL(new Blob([Uint8Array.from(atob(data), c=>c.charCodeAt(0))],{type:"audio/wav"})),showOptionsButton:true})
        node.appContext=document.querySelector("[data-v-app]").__vue_app__._context
        render(node,root)
        window.preview=root.querySelector("audio")
    }""", [vue.name, audio.name, audio_data])
    page.wait_for_function("()=>preview.readyState>=2 && preview.duration===24")


def exercise(user, account, env):
    with sync_playwright() as pw:
        browser = pw.chromium.launch(channel="msedge", headless=True,
            args=["--disable-gpu", "--mute-audio", "--disable-background-networking"])
        page = browser.new_page(viewport={"width":1440,"height":900}, locale="zh-CN")
        page.route("**/*", lambda r: r.continue_() if r.request.url.startswith(URL+"/")
                   and "/prompt" not in r.request.url else r.abort())
        page.add_init_script(f"localStorage['Comfy.userId']={json.dumps(account)};localStorage['Comfy.userName']='镜头组'")
        page.goto(URL, wait_until="domcontentloaded")
        page.wait_for_function("()=>Boolean(window.app?.graph && window.LiteGraph?.registered_node_types?.EmptyImage)")
        page.wait_for_timeout(750)
        page.keyboard.press("Escape")
        component(page)
        buttons = page.locator("#test-audio button")
        page.set_default_timeout(5000)
        def state():
            return page.evaluate("()=>[preview.muted,preview.volume,preview.playbackRate,preview.preservesPitch]")
        assert state()==[False,1,1,True]
        buttons.nth(1).click()
        assert state()==[True,1,1,True]
        buttons.last.click()
        volume = page.locator('[role="slider"]:visible').last
        volume.press("Home")
        assert state()==[True,0,1,True], state()
        for n in range(1,11):
            volume.press("ArrowRight")
            assert state()==[False,n/10,1,True], state()
        volume.press("Home")
        assert state()==[False,0,1,True], state()
        volume.press("End")
        assert state()==[False,1,1,True], state()
        print("volume_steps=11 zero_preserves_mute_flag=true positive_unmutes=true")
        page.keyboard.press("Escape")
        buttons.first.click()
        page.wait_for_function("()=>!preview.paused && preview.currentTime>0")
        for rate in (.5, 2, 1):
            buttons.last.click()
            page.get_by_role("menuitem",name="播放速度").hover()
            page.get_by_role("menuitemradio", name=f"{rate}倍", exact=True).click()
            assert state()==[False,1,rate,True], state()
            measured = page.evaluate("""async ()=>{
                // Exclude samples buffered at the previous speed from the steady-state measurement.
                await new Promise(r=>setTimeout(r,300))
                const stamp=performance.now(), start=preview.currentTime
                await new Promise(r=>setTimeout(r,1200))
                if (preview.paused || preview.error) throw Error('playback stopped')
                return (preview.currentTime-start)*1000/(performance.now()-stamp)
            }""")
            assert abs(measured-rate)<0.10, (rate,measured)
            print(f"clicked={rate} measured={measured:.3f} preservesPitch=true")
        buttons.first.click()
        page.wait_for_function("()=>preview.paused")
        stopped = page.evaluate("()=>preview.currentTime")
        page.wait_for_timeout(250)
        assert page.evaluate("()=>preview.currentTime")==stopped
        page.locator('#test-audio input[type=range]').press('Home')
        page.wait_for_function("()=>!preview.seeking && preview.currentTime===0")
        buttons.first.click()
        page.wait_for_function("()=>!preview.paused && preview.currentTime>0")
        print("pause=ok seek=ok resume=ok")
        browser.close()


if __name__ == "__main__":
    with TemporaryDirectory(prefix="better-cui-player-") as tmp:
        check(Path(tmp), exercise)

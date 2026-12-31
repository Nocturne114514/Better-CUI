"""在临时多用户后端核对原版收藏和工作流。只读取合成文件，不提交推理。"""
import json
import os
import subprocess
from playwright.sync_api import sync_playwright

BASE = "http://127.0.0.1:18192"


def browser_profiles(workflows):
    with sync_playwright() as pw:
        browser = pw.chromium.launch(channel="msedge", headless=True,
                                    args=["--disable-gpu", "--disable-background-networking"])
        for user, label, expected in [("studio_a", "镜头组", "a"), ("studio_b", "原画组", "b")]:
            # 每个浏览器上下文从用户选择页进入，避免复用前一位用户的 localStorage。
            page = browser.new_page()
            page.route("**/*", lambda r: r.continue_() if r.request.url.startswith(BASE + "/")
                       and "/prompt" not in r.request.url else r.abort())
            page.goto(BASE + "/", wait_until="domcontentloaded")
            page.get_by_text("Select a user", exact=True).click()
            page.get_by_text(label, exact=True).last.click()
            page.get_by_text("Next", exact=True).click()
            page.wait_for_function("()=>!!window.app?.graph && !!LiteGraph?.registered_node_types?.EmptyImage")
            page.evaluate("""window.store=[...document.querySelectorAll('[data-v-app]')]
                .find(e=>e.__vue_app__?.config.globalProperties.$pinia)?.__vue_app__.config.globalProperties.$pinia?._s;
                void 0""")
            page.wait_for_function("()=>Boolean(window.store?.get('workflowBookmark'))")
            result = page.evaluate("""async () => {
                const bm=store.get("workflowBookmark")
                await bm.loadBookmarks()
                const path="workflows/渐变示例.json"
                const resp=await app.api.getUserData(path)
                const doc=await resp.json()
                const a=bm.isBookmarked(path)
                const b=bm.isBookmarked("workflows/原画专用.json")
                const nested=bm.isBookmarked("workflows/视频/镜头 A+#1.json")
                if(app.api.user==="studio_b"){
                    await bm.setBookmarked("workflows/图像/双层合成.json", true)
                    await bm.setBookmarked("workflows/原画专用.json", false)
                }
                return [app.api.user,doc.extra.edited,a,b,nested]
            }""")
            assert result == [user, expected, expected == "a", expected == "b", expected == "a"], result
            page.unroute_all(behavior="wait")
            page.close()
        browser.close()
    assert json.loads((workflows / ".index.json").read_bytes())["preserve"] == [1, 2]
    print("library_profile_browser users=2 opened=match bookmarks=match nested=match writes=2 submitted=0",
          flush=True)


def verify(workflows):
    env = dict(os.environ, BETTER_CUI_LIBRARY_MULTI=str(workflows))
    cmd = ["cargo", "test", "--release", "--features", "metrics", "--locked", "--",
           "--ignored", "--test-threads=1", "--nocapture"]
    subprocess.run([*cmd, "library_multi_user"], env=env, check=True)
    browser_profiles(workflows)
    subprocess.run([*cmd, "library_browser_profile"], env=env, check=True)

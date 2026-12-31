"""核对原版优先批次的 /prompt 参数。浏览器只载入内置渐变图。
所有任务请求在本地返回合成确认，避免把测试图实际排入隔离后端。
"""
import json
import uuid
from urllib.parse import urlsplit

from compare import BASE, ROOT
from playwright.sync_api import sync_playwright


def main():
    requests = []
    cancelled = []
    # 与 Rust HTTP 测试使用同样的模拟编号。所有取消请求都在浏览器内完成。
    ids = [str(uuid.UUID(int=i)) for i in (1, 2)]

    def handle(route):
        req = route.request
        if not req.url.startswith(BASE + "/"):
            return route.abort()
        if req.method == "POST" and urlsplit(req.url).path in ("/prompt", "/api/prompt"):
            data = req.post_data_json
            requests.append((data.get("front", False), "number" in data))
            return route.fulfill(json={"prompt_id": str(uuid.uuid4()), "number": len(requests),
                                       "node_errors": {}})
        if req.method == "POST":
            path = urlsplit(req.url).path
            if path.endswith("/jobs/cancel"):
                cancelled.append((path, req.post_data_json))
                return route.fulfill(json={"cancelled": True})
            if path.endswith(("/cancel", "/queue", "/interrupt")):
                return route.abort()
        return route.continue_()

    with sync_playwright() as pw:
        browser = pw.chromium.launch(channel="msedge", headless=True,
                                     args=["--disable-gpu", "--disable-background-networking"])
        page = browser.new_page()
        page.route("**/*", handle)
        page.goto(BASE + "/", wait_until="domcontentloaded")
        page.wait_for_function("""() => Boolean(window.app?.graph && window.app?.queuePrompt
            && window.LiteGraph?.registered_node_types?.EmptyImage)""")
        doc = json.loads((ROOT / "examples/gradient.json").read_text("utf8"))
        page.evaluate("""async d=>{
            await app.loadGraphData(d,true,true)
            await app.queuePrompt(0,1)
            await app.queuePrompt(-1,2)
        }""", doc)
        assert requests == [(False, False), (True, False), (True, False)], requests
        page.keyboard.press("Control+Shift+Enter")
        for _ in range(50):
            if len(requests) > 3:
                break
            page.wait_for_timeout(100)
        assert requests[3:] == [(True, False)], requests
        print("browser_default=tail browser_front_batch=2 browser_ctrl_shift_enter=front posted_to_backend=0")
        # 原版空选择应直接返回。批量取消只请求一次，路径、字段和顺序全部对照。
        page.evaluate("""async ids => {
            await app.api.cancelJobs([])
            await app.api.cancelJobs(ids)
        }""", ids)
        assert cancelled == [("/api/jobs/cancel", {"job_ids": ids})], cancelled
        print("browser_cancel_batch=2 requests=1 empty_selection=ignored posted_to_backend=0")
        browser.close()


if __name__ == "__main__":
    main()

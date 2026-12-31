"""对照隔离版 ComfyUI 的校验与前端记录。只允许内置双实例图进入隔离队列。"""
import json
import tempfile
from urllib.parse import urlsplit
from pathlib import Path

from playwright.sync_api import sync_playwright

from compare import BASE, ROOT, compile_graph


def verify():
    source = json.loads((ROOT / "examples/instances.json").read_text("utf8"))
    with sync_playwright() as pw, tempfile.TemporaryDirectory(dir=ROOT / "target") as td:
        folder = Path(td)
        good = compile_graph(source, folder, "good")
        assert len(good) == 13 and BASE == "http://127.0.0.1:18189"
        browser = pw.chromium.launch(channel="msedge", headless=True,
                                     args=["--disable-gpu", "--disable-background-networking"])
        for node, accepted in [(2, True), (1, False)]:
            # 在序列化之后注入无效值，避开原版载入文件时的范围修正。
            # 改动与 Rust 提交前的画布数据对应，两侧校验同一份输入。
            bad = json.loads(json.dumps(source))
            bad["nodes"][node-1]["widgets_values"][0] = 0
            expected = compile_graph(bad, folder, f"bad-{node}")
            responses = []
            page = browser.new_page()

            def route_req(route):
                req = route.request
                if not req.url.startswith(BASE + "/"):
                    return route.abort()
                if req.method == "POST" and urlsplit(req.url).path in ("/prompt", "/api/prompt"):
                    body = req.post_data_json
                    if responses or body["prompt"] != good:
                        return route.abort()
                    body["prompt"][str(node)]["inputs"]["width"] = 0
                    assert body["prompt"] == expected
                    response = route.fetch(post_data=body, max_redirects=0)
                    responses.append((response.status, response.json()))
                    return route.fulfill(response=response)
                return route.continue_()

            page.route("**/*", route_req)
            page.goto(BASE + "/", wait_until="domcontentloaded")
            page.wait_for_function("""() => !!window.app?.graph && !!window.app.queuePrompt &&
                                      !!window.LiteGraph?.registered_node_types?.EmptyImage""")
            errors = page.evaluate("""async doc => {
                await app.loadGraphData(doc,true,true)
                await app.queuePrompt(0,1)
                return JSON.parse(JSON.stringify(app.lastNodeErrors ?? {}))
            }""", source)
            assert len(responses) == 1
            status, data = responses[0]
            assert status == (200 if accepted else 400)
            assert bool(data.get("prompt_id")) == accepted
            assert errors == data["node_errors"] and set(errors) == {str(node)}, list(errors)
            record = errors[str(node)]
            assert record["class_type"] == "EmptyImage"
            assert [e["extra_info"]["input_name"] for e in record["errors"]] == ["width"]
            print(f"browser_validation status={status} node={node} input=width prompt=match "
                  f"errors=match outputs_ignored={len(record['dependent_outputs'])}")
            page.close()
        browser.close()


if __name__ == "__main__":
    verify()

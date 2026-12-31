"""直接执行原版导出命令，比较浏览器下载的 JSON 和 Rust API 文件。
只使用合成样本，主动拦截浏览器排队请求，临时文件随测试销毁。
"""
import copy
import json
from pathlib import Path
import subprocess
import tempfile
from urllib.request import urlopen

from compare import BASE, EXE, ROOT
from playwright.sync_api import sync_playwright


def original(page, doc):
    # 使用应用命令与真实文件名输入框，覆盖 graphToPrompt 后可能的下载格式处理。
    page.evaluate("""async d => {
        await app.loadGraphData(d, true, true)
        void app.extensionManager.command.execute('Comfy.ExportWorkflowAPI')
    }""", doc)
    field = page.locator('[role="dialog"] input').last
    field.fill("synthetic")
    with page.expect_download(timeout=8000) as download:
        field.press("Enter")
    return json.loads(download.value.path().read_text("utf-8-sig"))


def check(page, temp, name, doc, runnable):
    expected = original(page, doc)
    path = temp / f"{name}.json"
    path.write_text(json.dumps(doc, ensure_ascii=False), "utf8")
    saved = path.read_bytes()

    def run(*args, ok=True):
        result = subprocess.run([EXE, path, "--catalog", temp / "catalog.json", *args],
                                capture_output=True)
        assert (result.returncode == 0) == ok, (name, args, result.stderr[-250:])

    out = temp / f"{name}.api.json"
    run("--export-api", out)
    result = json.loads(out.read_text("utf8"))
    assert expected == result, (name, list(expected), list(result))
    strict = temp / f"{name}.strict.json"
    run("--check", ok=runnable)
    run("--check", "--export-api", strict, ok=runnable)
    assert strict.exists() == runnable
    run("--export-api", path, ok=False)
    assert saved == path.read_bytes()
    print(f"api_download graph={name} nodes={len(expected)} runnable={int(runnable)} fields=match source=unchanged", flush=True)


def main():
    def sample(name):
        return json.loads((ROOT / f"examples/{name}.json").read_text("utf8"))

    with sync_playwright() as pw, tempfile.TemporaryDirectory(dir=ROOT / "target") as folder:
        temp = Path(folder)
        with urlopen(BASE + "/object_info", timeout=20) as response:
            (temp / "catalog.json").write_bytes(response.read())
        browser = pw.chromium.launch(channel="msedge", headless=True,
                                     args=["--disable-gpu", "--disable-background-networking"])
        page = browser.new_page()
        page.route("**/*", lambda r: r.continue_() if r.request.url.startswith(BASE + "/")
                   and "/prompt" not in r.request.url else r.abort())
        page.goto(BASE + "/", wait_until="domcontentloaded")
        page.wait_for_function("""() => !!window.app?.canvas
            && !!LiteGraph?.registered_node_types?.['CR Text Input Switch']""")
        draft = sample("preview-ports")
        check(page, temp, "draft", draft, False)
        # 在原版独立创建两段合成文本和一个文本开关。既检查未接线的草稿也检查已接线的版本。
        switches = page.evaluate("""async d => {
            await app.loadGraphData(d,true,true)
            const g = app.graph
            g.remove(g.getNodeById(3))
            g.remove(g.getNodeById(4))
            const n = LiteGraph.createNode("CR Text Input Switch")
            g.add(n)
            const save = () => JSON.parse(JSON.stringify(g.serialize()))
            const before = save()
            g.getNodeById(1).connect(0,n,0)
            g.getNodeById(2).connect(0,n,1)
            return [before, save()]
        }""", draft)
        for i, doc in enumerate(switches):
            check(page, temp, f"switch-{i}", doc, False)
        for name in ["gradient", "subgraph"]:
            doc = sample(name)
            check(page, temp, name, doc, True)
            muted = copy.deepcopy(doc)
            for node in muted["nodes"]:
                if node["type"] == "PreviewImage":
                    node["mode"] = 2
            check(page, temp, name + "-muted", muted, False)
        for node in draft["nodes"]:
            node["mode"] = 2
        check(page, temp, "all-muted", draft, False)
        browser.close()


if __name__ == "__main__":
    main()

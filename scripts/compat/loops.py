"""在隔离服务上用内置无模型循环对照浏览器、Rust 重开和真实执行结果。"""
import json
import subprocess
import tempfile
import time
from pathlib import Path
from urllib.request import urlopen

from playwright.sync_api import sync_playwright

from compare import BASE, EXE, ROOT


def example(mode, accumulate):
    """列表项和跨轮值独立传递。普通与步进模式刻意让输出与携带值类型不同。"""
    fields = {
        "simple": {"mode.num_iterations": 3},
        "For": {"mode.start_iteration_index": 2, "mode.max_iteration": 9, "mode.step": 3},
        "List": {"mode.list": ["1", 0]},
    }
    graph = {
        "2": {"class_type": "PrimitiveString", "inputs": {"value": "carried"}},
        "3": {"class_type": "StartLoop", "inputs": {
            "mode": mode, **fields[mode], "cache_iterations": False, "initial_iteration_value": ["2", 0]}},
        "4": {"class_type": "EndLoop", "inputs": {
            "output_value": ["3", 3 if mode == "List" else 0],
            "accumulate": accumulate, "next_iteration_value": ["3", 4]}},
        "5": {"class_type": "PreviewAny", "inputs": {"source": ["4", 0]}},
    }
    if mode == "List":
        graph["1"] = {"class_type": "TextToList", "inputs": {"text": "one|two|three", "delimiter": "|"}}
    return graph


def execution(graph):
    """排除本地化标题等展示信息，输入值、类型和连线不得变化。"""
    return {key: {field: n[field] for field in ("class_type", "inputs")} for key, n in graph.items()}


def run(graph, expected, output_ids=("5",)):
    # 只允许固定的合成图，防止对照脚本提交浏览器内残留的其他内容。
    assert BASE == "http://127.0.0.1:18189" and execution(graph) == expected
    body = json.dumps({"prompt": graph}).encode()
    with urlopen(BASE + "/prompt", data=body, timeout=15) as response:
        uid = json.load(response)["prompt_id"]
    deadline = time.monotonic() + 30
    while time.monotonic() < deadline:
        with urlopen(BASE + "/history/" + uid, timeout=10) as response:
            entry = json.load(response).get(uid)
        if entry:
            assert entry["status"]["completed"]
            return [entry["outputs"][key]["text"] for key in output_ids]
        time.sleep(.1)
    raise TimeoutError("等待循环结果超时")


def native(folder, catalog, doc, index, api):
    src = folder / f"source-{index}.json"
    src.write_text(json.dumps(doc), encoding="utf8")
    canvas = folder / f"canvas-{index}.json" if api else src
    dst = folder / f"out-{index}.json"
    if api:
        subprocess.run([EXE, src, "--catalog", catalog, "--import-api", canvas],
                       stdout=subprocess.DEVNULL, check=True)
    subprocess.run([EXE, canvas, "--catalog", catalog, "--export-api", dst],
                   stdout=subprocess.DEVNULL, check=True)
    return json.loads(canvas.read_bytes()), json.loads(dst.read_bytes())


def ports(doc):
    # 原版保存时省略无连线的控件位置，统一按接线口比较。位置数组须逐项一致。
    return {n["type"]: [
        [[p["name"], p["type"]] for p in n["inputs"] if "widget" not in p],
        [[p["name"], p["type"], p.get("shape")] for p in n["outputs"]],
        n["widgets_values"],
    ] for n in doc["nodes"] if n["type"] in {"StartLoop", "EndLoop"}}


def main():
    with sync_playwright() as pw, tempfile.TemporaryDirectory() as tmp:
        folder = Path(tmp)
        catalog = folder / "object_info.json"
        with urlopen(BASE + "/object_info", timeout=15) as response:
            catalog.write_bytes(response.read())
        browser = pw.chromium.launch(channel="msedge", headless=True,
                                     args=["--disable-gpu", "--disable-background-networking"])
        page = browser.new_page()
        page.route("**/*", lambda r: r.continue_() if r.request.url.startswith(BASE + "/")
                   and "/prompt" not in r.request.url else r.abort())
        page.goto(BASE + "/", wait_until="domcontentloaded")
        page.wait_for_function("()=>!!window.app?.canvas && !!LiteGraph?.registered_node_types?.EndLoop")
        for mode, values in [("simple", ["0", "1", "2"]), ("For", ["2", "5", "8"]),
                             ("List", ["one", "two", "three"])]:
            for accumulate in (True, False):
                api = example(mode, accumulate)
                ref = page.evaluate("""async api=>{
                    await app.loadApiJson({},'blank.json')
                    await app.loadApiJson(api,'loop.json')
                    return JSON.parse(JSON.stringify(await app.graphToPrompt()))
                }""", api)
                tag = f"{mode}-{int(accumulate)}"
                canvas, actual = native(folder, catalog, api, tag, True)
                assert ports(canvas) == ports(ref["workflow"]), (ports(canvas), ports(ref["workflow"]))
                _, saved = native(folder, catalog, ref["workflow"], "saved-" + tag, False)
                assert execution(saved) == execution(actual) == execution(ref["output"]) == api
                # 同时让原版重新加载 Rust 导出的画布，检查槽位及控件值。
                reopened = page.evaluate("""async doc=>{
                    await app.loadGraphData(doc,true,true)
                    return JSON.parse(JSON.stringify(await app.graphToPrompt()))
                }""", canvas)
                assert execution(reopened["output"]) == api
                expected = values if accumulate else values[-1:]
                assert run(actual, api) == run(ref["output"], api) == [expected]
                print(f"loop mode={mode} accumulate={accumulate} ports=match resave=match values={expected}", flush=True)
        # 两段循环共用一个列表输出，同时检验分线点、类型互不覆盖和跨轮值。
        # 只提交白名单中没有文件操作的 8 个节点，便签不应进入执行图。
        doc = json.loads((ROOT / "examples/loop-sums.json").read_bytes())
        ref = page.evaluate("""async doc=>{
            await app.loadGraphData(doc,true,true)
            return JSON.parse(JSON.stringify(await app.graphToPrompt()))
        }""", doc)
        _, actual = native(folder, catalog, doc, "sums", False)
        _, saved = native(folder, catalog, ref["workflow"], "sums-saved", False)
        wanted = execution(ref["output"])
        assert len(wanted) == 8 and execution(actual) == execution(saved) == wanted
        assert all(n["class_type"] in {"StartLoop", "EndLoop", "PreviewAny", "PrimitiveInt",
                                        "ComfyMathExpression"} for n in wanted.values())
        assert run(actual, wanted, ("8", "7")) == run(ref["output"], wanted, ("8", "7")) == [
            ["2", "5", "8"], ["2", "7", "15"]]
        print("loop_chain nodes=8 links=9 resave=match steps=2,5,8 sums=2,7,15", flush=True)
        browser.close()


if __name__ == "__main__":
    main()

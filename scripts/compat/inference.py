"""仅向 18190 的独立测试服务提交一次内置图的原版执行结果。
先在原版前端加载并保存，再对照 Rust 的提交图及上一轮实际下载的 PNG 像素。
"""
import argparse
import json
import os
import subprocess
import tempfile
import time
from io import BytesIO
from pathlib import Path
from urllib.parse import urlencode
from urllib.request import urlopen

import numpy as np
from PIL import Image
from playwright.sync_api import sync_playwright

from compare import ROOT, compare
from exposures import routes

BASE = "http://127.0.0.1:18190"


def reference(checkpoint=False, exposed=False, nested=False, megapixel=False):
    graph = "checkpoint" if checkpoint else "inference"
    doc = json.loads(Path(__file__).with_name(graph + ".json").read_text("utf8"))
    if megapixel:
        # 原版从内置单层图独立更改尺寸，再通过浏览器执行两层打包。
        # 不从 Rust 导出结果复制宽高，否则同一处错误可能使两边看起来一致。
        if not (checkpoint and exposed and nested):
            raise ValueError("Expected nested SDXL")
        latent, = [n for n in doc["nodes"] if n["type"] == "EmptyLatentImage"]
        latent["widgets_values"] = [1024, 1024, 1]
    if nested and not checkpoint:
        # 保留四个空号，验证原版与 Rust 在稀疏编号下都会创建实例 11、12。
        doc["last_node_id"] = 10
    if checkpoint:
        # 复用隔离服务中的单个文件，不从环境中接受图、提示词或地址。
        name = os.environ["BETTER_CUI_TEST_CHECKPOINT"]
        if not name.endswith(".safetensors") or any(c in name for c in "/\\:"):
            raise ValueError("Expected plain checkpoint filename")
        doc["nodes"][0]["widgets_values"][0] = name
    with sync_playwright() as pw, tempfile.TemporaryDirectory(dir=ROOT / "target") as td:
        browser = pw.chromium.launch(channel="msedge", headless=True,
                                     args=["--disable-gpu", "--disable-background-networking"])
        page = browser.new_page()
        page.route("**/*", lambda r: r.continue_() if r.request.url.startswith(BASE + "/") else r.abort())
        page.goto(BASE + "/", wait_until="domcontentloaded")
        page.wait_for_function("""() => Boolean(window.app?.graph && window.app?.graphToPrompt
            && window.LiteGraph?.registered_node_types?.BCUI_TinyDiffusion
            && window.LiteGraph?.registered_node_types?.BCUI_DeviceReport)""")
        if checkpoint:
            page.wait_for_function("""() => Boolean(LiteGraph.registered_node_types.BCUI_TrackCheckpoint
                && LiteGraph.registered_node_types['Seed (rgthree)'])""")
        if exposed:
            # 原版独立打包固定图。Rust 工作流仅用于浏览器回读，不参与下面的请求。
            packed = page.evaluate("""async ([d, deep])=>{
                await app.loadGraphData(d,true,true)
                const g=app.graph
                g.convertToSubgraph(new Set([3,4,5].map(i=>g.getNodeById(i))))
                if (deep) {
                    const child = g.getNodeById(11).subgraph
                    child.convertToSubgraph(new Set([child.getNodeById(3)]))
                }
                await new Promise(r=>requestAnimationFrame(r))
                return JSON.parse(JSON.stringify((await app.graphToPrompt()).workflow))
            }""", [doc, nested])
            if checkpoint:
                tag = "checkpoint-1024" if megapixel else "checkpoint-subgraph"
            else:
                tag = "tiny-cuda-nested" if nested else "tiny-cuda-subgraph"
            rust = json.loads((ROOT / "target" / f"{tag}-workflow.json").read_text("utf8"))
            ref = compare(page, Path(td), tag + "-native-pack", packed, BASE)
            if ref != compare(page, Path(td), tag + "-rust-pack", rust, BASE):
                raise ValueError("Independent API graphs differ")
            saved = page.evaluate("""async d=>{
                await app.loadGraphData(d,true,true)
                return JSON.parse(JSON.stringify((await app.graphToPrompt()).workflow))
            }""", rust)
            if routes(rust) != routes(saved):
                raise ValueError("Browser changed Rust preview routing")
            if routes(packed) != routes(rust):
                # 1.58.5 的二次打包可能遗留直指 #3 的失效引用。先保留原始
                # 差异，再通过真正的属性按钮修复，原版提交仍用其独立执行图。
                if not nested or set(routes(packed)) != {11} or routes(packed)[11][0]["sourceNodeId"] != "3":
                    raise ValueError("Unexpected preview routing difference")
                folder = Path(td)
                (folder / "native.json").write_text(json.dumps(packed), "utf8")
                subprocess.run(["cargo", "test", "--release", "--locked", "progress_repair_bridge"],
                               cwd=ROOT, env={**os.environ, "BETTER_CUI_REPAIR_CASES": td}, check=True)
                fixed = json.loads((folder / "fixed.json").read_text("utf8"))
                if routes(fixed) != routes(rust) or compare(page, folder, tag + "-fixed", fixed, BASE) != ref:
                    raise ValueError("Repair changed execution or retained invalid preview routing")
                reopened = page.evaluate("""async d=>{
                    await app.loadGraphData(d,true,true)
                    return JSON.parse(JSON.stringify((await app.graphToPrompt()).workflow))
                }""", fixed)
                if routes(reopened) != routes(rust):
                    raise ValueError("Reopening lost repaired preview")
                print("native_preview=stale source=11:3 repaired=11:12:3 undo=match browser_reopened=match")
            else:
                print("native_preview=match")
            paths = ["11:12:3", "11:5"] if nested else ["7:3", "7:5"]
            if not all(k in ref for k in paths) or len(routes(rust)[11 if nested else 7]) != 2:
                raise ValueError("Expected both live and decoded preview")
            print(f"exposed_browser source={','.join(paths)} rust_reopened=match independent_api=match")
            return ref
        return compare(page, Path(td), "checkpoint" if checkpoint else "tiny", doc, BASE)


def same_execution(submitted, recorded):
    """ComfyUI 执行时可能把 IS_CHANGED 的结果写回节点，甚至包含 NaN。
    只排除后端新增的这个顶层字段。输入里的同名参数、连接、类名与标题仍要逐项相等。
    """
    if not isinstance(recorded, dict) or recorded.keys() != submitted.keys():
        return False
    for node_id, before in submitted.items():
        after = recorded[node_id]
        if not isinstance(after, dict):
            return False
        if "is_changed" in after and "is_changed" not in before:
            after = {k: v for k, v in after.items() if k != "is_changed"}
        if after != before:
            return False
    return True


def verify_nested_output(image, workflow_path, reference_prompt):
    """对照原始 PNG 的执行图和工作流，避免把旧图或仅有缩略图的结果算成通过。
    只读本轮内置样例。元数据即使通过校验也不会作为提交给后端的请求。
    """
    if image.format != "PNG":
        raise ValueError("Expected an original PNG")
    workflow = json.loads(workflow_path.read_text("utf8"))
    if json.loads(image.info.get("workflow", "null")) != workflow:
        raise ValueError("Embedded workflow differs from the Rust submission")
    if not same_execution(reference_prompt, json.loads(image.info.get("prompt", "null"))):
        raise ValueError("Embedded execution graph differs from the browser")
    print("nested_png workflow=match execution=match full_resolution=decoded")


def execute(prompt, device, checkpoint=False):
    # 固定节点白名单，避免误把其他图或原版上次的会话内容送入队列。
    types = {"BCUI_TinyDiffusion", "EmptyLatentImage", "KSampler", "VAEDecode",
             "PreviewImage", "BCUI_DeviceReport"}
    if checkpoint:
        types.remove("BCUI_TinyDiffusion")
        types.update({"CheckpointLoaderSimple", "BCUI_TrackCheckpoint", "CLIPTextEncode", "Seed (rgthree)"})
        if prompt["10"]["inputs"]["seed"] != 12345 or prompt["11:12:3" if "11:12:3" in prompt else "3"]["inputs"]["seed"] != ["10", 0]:
            raise ValueError("Expected fixed seed connection")
    if len(prompt) != (10 if checkpoint else 6) or {n["class_type"] for n in prompt.values()} != types:
        raise ValueError("Unexpected graph")
    body = json.dumps({"prompt": prompt}).encode()
    with urlopen(BASE + "/prompt", data=body, timeout=15) as response:
        key = json.load(response)["prompt_id"]
    deadline = time.monotonic() + (2400 if checkpoint else 90)
    while time.monotonic() < deadline:
        with urlopen(BASE + "/history/" + key, timeout=10) as response:
            task = json.load(response).get(key)
        if task:
            if task["status"]["status_str"] != "success" or not same_execution(prompt, task["prompt"][2]):
                raise RuntimeError("Reference task failed or executed a different graph")
            outputs = task["outputs"]
            report = json.loads(outputs["6"]["text"][0])
            for field in ("unet_device", "decoder_device"):
                if report[field].split(":")[0] != device:
                    raise RuntimeError("Unexpected backend device")
            if checkpoint:
                if not 8 <= report["unet"] <= 16 or report["decoder"] != 1 or report["cuda_allocated"] <= 0:
                    raise ValueError("Incorrect forward pass count")
                print("reference backend", report)
            output = next(k for k, node in prompt.items() if node["class_type"] == "PreviewImage")
            query = urlencode(outputs[output]["images"][0])
            with urlopen(BASE + "/view?" + query, timeout=10) as response:
                return Image.open(BytesIO(response.read())).convert("RGB")
        time.sleep(.2)
    raise TimeoutError("No history for reference graph")


if __name__ == "__main__":
    parser = argparse.ArgumentParser()
    parser.add_argument("device", choices=["cpu", "cuda", "cuda-subgraph", "cuda-nested", "checkpoint", "checkpoint-subgraph", "checkpoint-1024"])
    mode = parser.parse_args().device
    checkpoint = mode.startswith("checkpoint")
    megapixel = mode == "checkpoint-1024"
    nested = megapixel or mode in ("cuda-nested", "checkpoint-subgraph")
    exposed = mode == "cuda-subgraph" or nested
    device = "cuda" if checkpoint or exposed else mode
    src = f"{mode}-result.png" if checkpoint else f"tiny-{mode}-result.png"
    result = ROOT / "target" / src
    with Image.open(result) as image:
        actual = image.convert("RGB")
        api = reference(checkpoint, exposed, nested, megapixel)
        if nested:
            verify_nested_output(image, result.with_name(src.replace("-result.png", "-workflow.json")), api)
    expected = execute(api, device, checkpoint)
    size = (1024, 1024) if megapixel else (512, 384) if checkpoint else (256, 192)
    if actual.size != size or expected.size != actual.size:
        raise ValueError("Incorrect output dimensions")
    # 忽略 PNG 保存时写入的工作流和任务元数据，只比较同一设备上的解码像素。
    delta = np.abs(np.asarray(actual, dtype=np.int16) - np.asarray(expected, dtype=np.int16))
    changed = np.any(delta, axis=2).sum()
    print(f"device={device} rgb_pixels={actual.width * actual.height} changed={changed} max_delta={delta.max()} mean={delta.mean():.6f}")
    if changed:
        raise ValueError("Pixel mismatch")

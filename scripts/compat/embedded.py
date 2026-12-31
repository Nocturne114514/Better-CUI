"""原版实际文件导入与 Rust 对照。只构造合成的渐变图和子图，浏览器不允许提交。"""
import base64
from io import BytesIO
import json
from pathlib import Path
import subprocess
import tempfile
from urllib.request import urlopen

from PIL import Image, PngImagePlugin
from playwright.sync_api import sync_playwright

from compare import BASE, ROOT, EXE
from film import mux


def fixture(ext, api, workflow):
    """按核心节点的 tEXt 和 EXIF 协议生成文件，不在像素中嵌入其他数据。"""
    data = BytesIO()
    image = Image.new("RGB", (12, 8), (90, 140, 210))
    if ext == "png":
        meta = PngImagePlugin.PngInfo()
        meta.add_text("prompt", json.dumps(api))
        if workflow is not None:
            meta.add_text("workflow", json.dumps(workflow))
        image.save(data, "PNG", pnginfo=meta)
    else:
        exif = image.getexif()
        exif[0x0110] = "prompt:" + json.dumps(api)
        if workflow is not None:
            exif[0x010F] = "workflow:" + json.dumps(workflow)
        image.save(data, "WEBP", exif=exif, lossless=True)
    return data.getvalue()


def main():
    api = json.loads((ROOT / "examples/api/gradient.json").read_text("utf8"))
    graph = json.loads((ROOT / "examples/subgraph.json").read_text("utf8"))
    with sync_playwright() as pw, tempfile.TemporaryDirectory(dir=ROOT / "target") as folder:
        tmp = Path(folder)
        cat = tmp / "catalog.json"
        with urlopen(BASE + "/object_info", timeout=20) as response:
            cat.write_bytes(response.read())
        browser = pw.chromium.launch(channel="msedge", headless=True,
                                     args=["--disable-gpu", "--disable-background-networking"])
        page = browser.new_page()
        page.route("**/*", lambda r: r.continue_() if r.request.url.startswith(BASE + "/")
                   and "/prompt" not in r.request.url else r.abort())
        page.goto(BASE + "/", wait_until="domcontentloaded")
        page.wait_for_function("()=>!!window.app?.canvas && !!LiteGraph?.registered_node_types?.PrimitiveString")
        for ext in ("png", "webp", "mp4", "webm"):
            for mode, doc in [("prompt", None), ("both", graph)]:
                path = tmp / (mode + "." + ext)
                if ext in ("mp4", "webm"):
                    raw = mux(path, api, doc)
                else:
                    raw = fixture(ext, api, doc)
                    path.write_bytes(raw)
                # 每次先清空当前图，避免导入没有发生却读回前一例的结果。
                output = page.evaluate("""async ([b64,name,type])=>{
                    await app.loadApiJson({}, "empty.json")
                    const data=Uint8Array.from(atob(b64), c=>c.charCodeAt(0))
                    await app.handleFile(new File([data],name,{type}))
                    return JSON.parse(JSON.stringify((await app.graphToPrompt()).output))
                }""", [base64.b64encode(raw).decode(), path.name, ("video/" if ext in ("mp4", "webm") else "image/") + ext])
                dst = tmp / (path.name + ".json")
                subprocess.run([EXE, path, "--catalog", cat, "--export-api", dst],
                               stdout=subprocess.DEVNULL, check=True)
                actual = json.loads(dst.read_text("utf8"))
                assert actual and actual == output, (ext, mode, list(actual), list(output))
                assert (actual == api) == (doc is None)
                assert path.read_bytes() == raw
                print(f"embedded_browser type={ext} mode={mode} nodes={len(actual)} execution=match source=unchanged", flush=True)
        # 后端允许省略可选值；原版重新导出时会补上默认控件。
        # 对照实际的原版执行图，尤其要区分隐藏 codec 和动态 format.codec。
        from ebml import graph
        short = graph("mkv", "embedded_probe")
        for field in ("bit_depth", "color_space", "chroma_subsampling", "codec"):
            del short["2"]["inputs"][field]
        del short["3"]["inputs"]["codec"]
        path = tmp / "defaults.mkv"
        raw = mux(path, short)
        reference = page.evaluate("""async api=>{
            await app.loadApiJson(api,"defaults.json")
            return JSON.parse(JSON.stringify((await app.graphToPrompt()).output))
        }""", short)
        dst = tmp / "defaults.api.json"
        subprocess.run([EXE, path, "--catalog", cat, "--export-api", dst],
                       stdout=subprocess.DEVNULL, check=True)
        actual = json.loads(dst.read_bytes())
        assert set(actual) == set(reference) == set(short)
        for key in short:
            assert actual[key]["inputs"] == reference[key]["inputs"], (
                key, actual[key]["inputs"], reference[key]["inputs"])
        assert path.read_bytes() == raw
        print("embedded_browser type=mkv original_input=api_json optional_defaults=match source=unchanged", flush=True)
        # 旧版 LoadVideo 把按钮占位符也放进了执行图，原版回读后只在画布保留该值。
        old = {"1": {"class_type": "LoadVideo", "inputs": {"file": "timing.mp4", "upload": "image"}},
               "2": {"class_type": "SaveVideo", "inputs": {"video": ["1", 0], "filename_prefix": "test",
                      "format": "auto", "format.codec": "auto", "codec": "auto"}}}
        source = tmp / "old.mp4"
        mux(source, old)
        reference = page.evaluate("""async b64=>{
            await app.loadApiJson({}, "empty.json")
            const data=Uint8Array.from(atob(b64), c=>c.charCodeAt(0))
            await app.handleFile(new File([data],"old.mp4",{type:"video/mp4"}))
            const {workflow,output}=await app.graphToPrompt()
            return [workflow.nodes.find(n=>n.type==="LoadVideo").widgets_values,output]
        }""", base64.b64encode(source.read_bytes()).decode())
        canvas, api_out = tmp / "old.canvas.json", tmp / "old.api.json"
        for src, flag, dest in [(source, "--import-api", canvas), (canvas, "--export-api", api_out)]:
            subprocess.run([EXE, src, "--catalog", cat, flag, dest], stdout=subprocess.DEVNULL, check=True)
        values = next(n["widgets_values"] for n in json.loads(canvas.read_bytes())["nodes"] if n["type"] == "LoadVideo")
        assert values == reference[0] == ["timing.mp4", "image"]
        actual = json.loads(api_out.read_bytes())
        assert all(actual[k]["inputs"] == reference[1][k]["inputs"] for k in old)
        print("embedded_browser type=mp4 legacy_upload=canvas_only inputs=match", flush=True)
        # 旧 PNG 会带上上传按钮和上次运行的文本。原版重新提交时移除两者，
        # Rust 另保留只读文本，必须按数值序号还原，不能改变上游连接。
        old_png = {
            "1": {"class_type": "LoadImage", "inputs": {"image": "sample.png", "upload": "image"}},
            "2": {"class_type": "PreviewImage", "inputs": {"images": ["1", 0]}},
            "3": {"class_type": "PrimitiveStringMultiline", "inputs": {"value": "initial"}},
            "4": {"class_type": "ShowText|pysssss", "inputs": {"text": ["3", 0], "text_1": "B", "text_0": "A"}},
        }
        raw = fixture("png", old_png, None)
        source = tmp / "old.png"
        source.write_bytes(raw)
        reference = page.evaluate("""async b64=>{
            await app.loadApiJson({}, "empty.json")
            const data=Uint8Array.from(atob(b64), c=>c.charCodeAt(0))
            await app.handleFile(new File([data],"old.png",{type:"image/png"}))
            const {workflow,output}=await app.graphToPrompt()
            return [workflow.nodes.find(n=>n.type==="LoadImage").widgets_values,output]
        }""", base64.b64encode(raw).decode())
        canvas, api_out = tmp / "png.canvas.json", tmp / "png.api.json"
        for src, flag, dest in [(source, "--import-api", canvas), (canvas, "--export-api", api_out)]:
            subprocess.run([EXE, src, "--catalog", cat, flag, dest], stdout=subprocess.DEVNULL, check=True)
        nodes = {n["type"]: n["widgets_values"] for n in json.loads(canvas.read_bytes())["nodes"]}
        assert nodes["LoadImage"] == reference[0] == ["sample.png", "image"]
        assert nodes["ShowText|pysssss"] == [["A", "B"]]
        actual = json.loads(api_out.read_bytes())
        assert set(actual) == set(reference[1]) == set(old_png)
        assert all(actual[k]["inputs"] == reference[1][k]["inputs"] for k in old_png)
        assert source.read_bytes() == raw
        print("embedded_browser type=png legacy_upload=canvas_only text_preview=ordered inputs=match source=unchanged", flush=True)
        # 开关只接一支时，原版约束另一支。实际存入文件的模板端口
        # 可能仍为星号，连线的类型和输出类型则均应是上游的具体类型。
        for both in (False, True):
            switch = {
                "1": {"class_type": "PrimitiveStringMultiline", "inputs": {"value": "first"}},
                "2": {"class_type": "PrimitiveString", "inputs": {"value": "second"}},
                "3": {"class_type": "ComfySwitchNode", "inputs": {"switch": False, "on_false": ["1", 0]}},
            }
            if both:
                switch["3"]["inputs"]["on_true"] = ["2", 0]
            reference = page.evaluate("""async api=>{
                await app.loadApiJson(api,"switch.json")
                const n=app.graph.getNodeById(3)
                const {output}=await app.graphToPrompt()
                return [n.inputs.map(p=>[p.name,p.type]), n.outputs[0].type, output["3"].inputs]
            }""", switch)
            src = tmp / f"switch-{both}.json"
            src.write_text(json.dumps(switch), encoding="utf8")
            canvas = tmp / f"switch-{both}.canvas.json"
            dst = tmp / f"switch-{both}.api.json"
            for source, flag, dest in [(src, "--import-api", canvas), (canvas, "--export-api", dst)]:
                subprocess.run([EXE, source, "--catalog", cat, flag, dest], stdout=subprocess.DEVNULL, check=True)
            doc = json.loads(canvas.read_bytes())
            n = next(n for n in doc["nodes"] if n["type"] == "ComfySwitchNode")
            actual = [[[p["name"], p["type"]] for p in n["inputs"]], n["outputs"][0]["type"],
                      json.loads(dst.read_bytes())["3"]["inputs"]]
            assert actual == reference, (actual, reference)
            assert all(link[5] == "STRING" for link in doc["links"])
            print(f"embedded_browser switch_branches={len(doc['links'])} ports=match inputs=match", flush=True)
        # 直接使用随项目附带的后端出图。后端会将 SolidMask 整数值转换为浮点，
        # 字段和类型按文件中实际的 prompt 核对，同时检查两种来源的画布完全一致。
        canvases = []
        for ext in ("png", "webp"):
            path = ROOT / f"examples/api/gradient.{ext}"
            before = path.read_bytes()
            with Image.open(path) as img:
                if ext == "png":
                    assert "workflow" not in img.info
                    embedded = json.loads(img.info["prompt"])
                    pixels = img.convert("RGB").tobytes()
                else:
                    assert 0x010F not in img.getexif()
                    embedded = json.loads(img.getexif()[0x0110].removeprefix("prompt:"))
                    assert pixels == img.convert("RGB").tobytes()
            canvas = tmp / f"restored-{ext}.json"
            dst = tmp / f"recovered-{ext}.json"
            for src, flag, dest in [(path, "--import-api", canvas), (canvas, "--export-api", dst)]:
                subprocess.run([EXE, src, "--catalog", cat, flag, dest],
                               stdout=subprocess.DEVNULL, check=True)
            canvases.append(canvas.read_bytes())
            # 排序后逐字比较，避免 Python 中 1 == 1.0 等价造成假阳性。
            assert json.dumps(json.loads(dst.read_text("utf8")), sort_keys=True) == json.dumps(embedded, sort_keys=True)
            assert embedded == api and path.read_bytes() == before
        assert canvases[0] == canvases[1]
        print(f"embedded_examples rgb_pixels={len(pixels) // 3} canvas=byte_identical field_types=match source=unchanged", flush=True)
        browser.close()


if __name__ == "__main__":
    main()

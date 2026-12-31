"""用排序前后的同一份 /object_info 核对控件顺序、画面和执行参数。

浏览器仅加载仓库示例。Rust 可另外离线检查本机画布，不提交任务。
"""
import argparse
import json
import hashlib
from pathlib import Path
import subprocess
import tempfile
from urllib.parse import urlsplit
from urllib.request import urlopen

from playwright.sync_api import sync_playwright
from compare import ROOT, BASE, EXE


def flattened(api):
    """API 导入将示例里的子图实例路径转为平面 ID，同步比对每个上游。"""
    ids = {key: key.replace(":", "_") for key in api}
    assert len(set(ids.values())) == len(api)
    result = {}
    for key, item in api.items():
        inputs = dict(item["inputs"])
        for name, value in inputs.items():
            if (isinstance(value, list) and len(value) == 2
                    and isinstance(value[0], str) and value[0] in ids):
                inputs[name] = [ids[value[0]], value[1]]
        result[ids[key]] = {**item, "inputs": inputs}
    return result


def compare_local(exe, folder, tmp, catalogs):
    """真实工作流仅交给两个离线 Rust 进程，文件名和内容不进入浏览器或日志。"""
    files = sorted(f for f in folder.iterdir() if f.is_file() and f.suffix.lower() == ".json")
    if not files:
        raise ValueError("未找到可对照的 JSON 工作流")
    count = 0
    for source in files:
        original = hashlib.sha256(source.read_bytes()).digest()
        doc = json.loads(source.read_text("utf-8-sig"))
        for index in range(-1, len(doc.get("definitions", {}).get("subgraphs", []))):
            count += 1
            pair = []
            for catalog in catalogs:
                png = tmp / "canvas.png"
                command = [exe, source, "--catalog", catalog, "--render", png]
                if index >= 0:
                    command += ["--subgraph", str(index)]
                status = subprocess.run(command, capture_output=True).returncode
                if status:
                    raise RuntimeError(f"画布 {count} 渲染失败，退出码 {status}")
                pair.append(png.read_bytes())
                png.unlink()
            if pair[0] != pair[1]:
                raise ValueError(f"画布 {count} 像素不一致")
        if original != hashlib.sha256(source.read_bytes()).digest():
            raise ValueError(f"检查画布 {count} 期间源文件有变化")
    print(f"catalog_frames files={len(files)} scopes={count} png_identical={count} originals=unchanged submitted=0")


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("--exe", type=Path, default=EXE)
    parser.add_argument("--workflows", type=Path, help="可选，只在本机比较工作流画面")
    args = parser.parse_args()
    with urlopen(BASE + "/object_info", timeout=30) as response:
        info = json.load(response)
    # 有意将字典的所有层按名称排序，显式数组顺序保持不变。
    ordered = json.dumps(info, ensure_ascii=False)
    sorted_info = json.dumps(info, sort_keys=True, ensure_ascii=False)
    assert list(info["EmptyImage"]["input"]["required"]) != sorted(info["EmptyImage"]["input"]["required"])
    served = []

    def route(r):
        url = r.request.url
        path = urlsplit(url).path
        if not url.startswith(BASE + "/") or "/prompt" in path:
            r.abort()
        elif path in ("/api/object_info", "/object_info"):
            served.append(path)
            r.fulfill(status=200, content_type="application/json", body=sorted_info)
        else:
            r.continue_()

    def browser_graph(doc):
        return page.evaluate("""async doc => {
            await app.loadGraphData(doc, true, true)
            const {workflow,output} = await app.graphToPrompt()
            return JSON.parse(JSON.stringify({workflow,output}))
        }""", doc)

    with tempfile.TemporaryDirectory() as td, sync_playwright() as pw:
        tmp = Path(td)
        regular, sorted_path = tmp / "live.json", tmp / "sorted.json"
        regular.write_text(ordered, "utf8")
        sorted_path.write_text(sorted_info, "utf8")

        def convert(source, flag, name, catalog=sorted_path):
            path = tmp / name
            subprocess.run([args.exe, source, "--catalog", catalog, flag, path],
                           check=True, stdout=subprocess.DEVNULL)
            return path

        browser = pw.chromium.launch(channel="msedge", headless=True,
                                     args=["--disable-gpu", "--disable-background-networking"])
        page = browser.new_page()
        page.route("**/*", route)
        page.goto(BASE + "/", wait_until="domcontentloaded")
        page.wait_for_function("""() => Boolean(window.app?.graph && window.app?.graphToPrompt
            && window.app?.loadGraphData && window.LiteGraph?.registered_node_types?.EmptyImage)""")
        assert served, "未拦截目录，无法验证浏览器读取了排序副本"
        print("Edge", browser.version, "catalog=sorted")
        names = page.evaluate("""() => LiteGraph.createNode('EmptyImage').widgets.map(w => w.name)""")
        assert names == ["width", "height", "batch_size", "color"]
        print("EmptyImage", names)
        for name in ("gradient", "batch", "video", "subgraph", "routed-subgraph", "reroutes"):
            source = ROOT / f"examples/{name}.json"
            ref = browser_graph(json.loads(source.read_text("utf8")))
            saved = tmp / f"{name}-browser.json"
            saved.write_text(json.dumps(ref["workflow"], ensure_ascii=False), "utf8")
            for tag, path in (("original", source), ("resaved", saved)):
                api = convert(path, "--export-api", f"{name}-{tag}.json")
                assert json.loads(api.read_text("utf8")) == ref["output"], (name, tag)
            # 重新生成画布会改变显示布局并展开子图。比较原版重开后
            # 实际识别的执行图，同时检查两份目录下 Rust 的光栅化结果。
            restored = convert(api, "--import-api", f"{name}-restored.json")
            reopened = browser_graph(json.loads(restored.read_text("utf8")))["output"]
            assert reopened == flattened(ref["output"]), (name, "restored")
            a = convert(source, "--render", f"{name}-live.png", regular)
            b = convert(source, "--render", f"{name}-sorted.png")
            assert a.read_bytes() == b.read_bytes(), (name, "pixels")
            print(f"{name} nodes={len(reopened)} original=match resaved=match restored=match pixels=match")
        browser.close()
        if args.workflows:
            compare_local(args.exe, args.workflows, tmp, (regular, sorted_path))


if __name__ == "__main__":
    main()

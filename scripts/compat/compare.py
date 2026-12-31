"""在独立、无持久化身份的 Edge 实例中对照原版前端。只运行本地合成案例。
调用 graphToPrompt 而不排队。Rust 再读取一次浏览器重新序列化的文件，
以便发现数组定位、种子、连线和子图协议差异。失败时只打印节点 ID 和字段名。
"""
import argparse
import json
import subprocess
import tempfile
from pathlib import Path
from playwright.sync_api import sync_playwright

ROOT = Path(__file__).resolve().parents[2]
BASE = "http://127.0.0.1:18189"
EXE = ROOT / "target/release/Better-CUI.exe"


def compile_graph(doc, folder, tag, base=BASE):
    path = folder / f"{tag}.json"
    out = folder / f"{tag}.api.json"
    path.write_text(json.dumps(doc, ensure_ascii=False), "utf8")
    subprocess.run([EXE, path, "--export-api", out, "--server", base],
                   stdout=subprocess.DEVNULL, check=True)
    return json.loads(out.read_text("utf8"))


def route_signature(doc):
    """线条色彩和画布视角可由偏好决定，比较分线拓扑、控制点及旧节点文字。"""
    result = []
    for graph in [doc, *doc.get("definitions", {}).get("subgraphs", [])]:
        table = graph if "reroutes" in graph else graph.get("extra", {})
        points = sorted((p["id"], p.get("parentId"), p["pos"], sorted(p["linkIds"]))
                        for p in table.get("reroutes", []))
        ends = sorted((l["id"], l["parentId"])
                      for l in [*graph["links"], *table.get("linkExtensions", [])]
                      if isinstance(l, dict) and l.get("parentId") is not None)
        legacy = sorted((n["id"], n["pos"], n["outputs"][0]["name"], n["properties"]["showOutputText"])
                        for n in graph["nodes"] if n["type"] == "Reroute")
        if points or ends or legacy:
            # 旧版根图可以没有 UUID，原版首次保存才会生成。严格比较子图和所有分线点 ID。
            result.append(("root" if graph is doc else graph["id"], points, ends, legacy))
    return result


def compare(page, folder, name, doc, base=BASE):
    reference = page.evaluate("""async doc => {
        await window.app.loadGraphData(doc, true, true);
        const { workflow, output } = await window.app.graphToPrompt();
        return JSON.parse(JSON.stringify({ workflow, output }));
    }""", doc)
    if name.startswith("route") or name == "reroutes":
        before, after = route_signature(doc), route_signature(reference["workflow"])
        assert before and before == after, (name, before, after)
    expected = reference["output"]
    if not expected:
        raise ValueError("原版返回空图")
    reopened = page.evaluate("""async saved => {
        await window.app.loadGraphData(saved, true, true);
        return JSON.parse(JSON.stringify((await window.app.graphToPrompt()).output));
    }""", reference["workflow"])
    if reopened != expected:
        raise ValueError(f"{name} 在原版重开后发生变化")
    for suffix, data in [("input", doc), ("resaved", reference["workflow"])]:
        result = compile_graph(data, folder, f"{name}-{suffix}", base)
        if result != expected:
            for nid in set(expected) | set(result):
                a = expected.get(nid, {})
                b = result.get(nid, {})
                if a != b:
                    inputs, other = a.get("inputs", {}), b.get("inputs", {})
                    print(nid, [k for k in a.keys() | b.keys() if a.get(k) != b.get(k)],
                          [k for k in inputs.keys() | other.keys() if inputs.get(k) != other.get(k)])
            raise ValueError(f"{name} {suffix} 与原版执行图不同")
    print(f"{name} nodes={len(expected)} source=match browser_resaved=match")
    return expected


def compare_ports(page, folder, promoted):
    # 原版提供改名、断线和删除。移动用 Rust 保存后交给原版重新装载，
    # 检查边界顺序以及压缩控件后是否仍指向同一个执行输入。
    reference = page.evaluate("""async d => {
        await app.loadGraphData(d,true,true)
        const g = app.graph.getNodeById(7).subgraph
        const snapshot = async () => {
            const {workflow,output} = await app.graphToPrompt()
            const def = workflow.definitions.subgraphs[0]
            const signature = p => [p.name, p.label || "", p.linkIds.length]
            return JSON.parse(JSON.stringify({
                output, inputs:def.inputs.map(signature),outputs:def.outputs.map(signature)
            }))
        }
        g.renameInput(g.inputs[1],"主画面")
        g.renameOutput(g.outputs[1],"蒙版")
        const label = await snapshot()
        g.removeInput(g.inputs[3])
        g.removeOutput(g.outputs[1])
        const removed = await snapshot()
        g.inputs.find(p=>p.name==="source").disconnect()
        return {label,removed,disconnected:await snapshot()}
    }""", promoted)

    for stage, key in [("label", "label"), ("move", "label"), ("remove", "removed"),
                       ("disconnect", "disconnected")]:
        doc = json.loads((ROOT / f"target/compat-port-{stage}.json").read_text("utf8"))
        # 对比原版独立编辑的结果，放宽不同的排列顺序。再单独验证 Rust 的排列在原版重存后仍然成立。
        ref = reference[key]
        definition = doc["definitions"]["subgraphs"][0]
        saved = page.evaluate("""async doc => {
            await app.loadGraphData(doc,true,true)
            return JSON.parse(JSON.stringify(await app.graphToPrompt()))
        }""", doc)
        assert saved["output"] == ref["output"], stage
        child = saved["workflow"]["definitions"]["subgraphs"][0]
        for side in ("inputs", "outputs"):
            def signature(ports):
                return [[p["name"], p.get("label", ""), len(p["linkIds"])] for p in ports]
            want = signature(definition[side])
            assert sorted(want) == sorted(ref[side]), (stage, side, "independent")
            assert signature(child[side]) == want, (stage, side, "reopened")
        if stage != "disconnect":
            assert compare(page, folder, f"port-{stage}", doc) == ref["output"]
        else:
            # source 为必填端口。原版输出省略该字段，Rust 在运行前即拒绝。
            assert "source" not in saved["output"]["7:5"]["inputs"]
            for item in (doc,saved["workflow"]):
                path = folder / "missing-source.json"
                path.write_text(json.dumps(item), "utf8")
                result = subprocess.run([EXE, path, "--check", "--server", BASE],
                                        capture_output=True, encoding="utf8")
                assert result.returncode and "缺少输入 source" in result.stderr
            print("port-disconnect source=absent rust_preflight=rejected browser_resaved=rejected")


def compare_route_migration(page, folder, original):
    # 原版独立框选节点和点后进行两次结构编辑。两端分别生成连线 ID，
    # 先核对点的图层、坐标和逻辑输入，随后 compare 严格核对 Rust 文件重存后的 ID 和反向引用。
    baseline = page.evaluate("""async doc => {
        await app.loadGraphData(doc, true, true)
        const g = app.graph
        const markers = [[1,[280,370]],[2,[284,110]],[2,[525,100]],
                         [4,[555,307]],[5,[840,80]],[5,[899,200]]]
        for (const [link,pos] of markers) g.createReroute(pos,g.getLink(link))
        const selection = new Set([4,5].map(i=>g.getNodeById(i)))
        for (const i of [3,4,5]) selection.add(g.reroutes.get(i))
        g.convertToSubgraph(selection)
        const packed = JSON.parse(JSON.stringify(await app.graphToPrompt()))
        g.unpackSubgraph(g.getNodeById(7))
        const unpacked = JSON.parse(JSON.stringify(await app.graphToPrompt()))
        return {packed,unpacked}
    }""", original)
    for stage in ("packed", "unpacked"):
        doc = json.loads((ROOT / f"target/compat-route-{stage}.json").read_text("utf8"))
        result = compare(page, folder, f"route-{stage}", doc)
        assert result == baseline[stage]["output"]
        signatures = route_signature(doc)
        assert sum(len(sig[1]) for sig in signatures) == 6
        if stage == "packed":
            def layers(d):
                return [[(p[0], p[2]) for p in sig[1]] for sig in route_signature(d)]
            assert layers(doc) == layers(baseline["packed"]["workflow"])
        else:
            # 原版展开有时会将入线上的点悬空。要求 Rust 保留全部非空路径。
            assert all(p[3] for p in signatures[0][1])
            floating = sum(bool(p.get("floating")) for p in
                           baseline["unpacked"]["workflow"]["extra"]["reroutes"])
            print(f"route_migration layers=match outputs=match active_points=6 browser_floating_flags={floating}")


def compare_edits(page, folder):
    # 两端分别将同一组节点转换，比较实际任务参数及实例路径。临时文件只来自
    # subgraph_edit_pixels 测试，避免把用户的工作流载入浏览器。
    original = json.loads((ROOT / "examples/gradient.json").read_text("utf8"))
    reference = page.evaluate("""async doc => {
        await window.app.loadGraphData(doc, true, true);
        const g = window.app.graph;
        const prompt = async () => JSON.parse(JSON.stringify((await window.app.graphToPrompt()).output));

        g.convertToSubgraph(new Set([4,5].map(id => g.getNodeById(id))));
        const packed = await prompt();
        const child = g.getNodeById(7).subgraph;
        child.convertToSubgraph(new Set([child.getNodeById(4)]));
        const nested = await prompt();
        child.unpackSubgraph(child.getNodeById(8));
        const inner = await prompt();
        g.unpackSubgraph(g.getNodeById(7));
        const unpacked = await prompt();
        return {packed, nested, inner, unpacked};
    }""", original)
    for name, stage in [("packed", "packed"), ("nested", "nested"),
                        ("inner-unpacked", "inner"), ("unpacked", "unpacked")]:
        data = json.loads((ROOT / f"target/compat-{name}.json").read_text("utf8"))
        result = compare(page, folder, name, data)
        if result != reference[stage]:
            raise ValueError(f"{name} 原版执行图不一致，节点 ID {list(reference[stage])} / {list(result)}")
    # 原版独立创建两层分线点。两边打包时会以不同顺序创建连线，
    # 此处比较分线点的全图编号；在 compare 中再分别校验每条线的目标和父链。
    allocated = page.evaluate("""async doc => {
        await app.loadGraphData(doc, true, true)
        const g = app.graph
        g.convertToSubgraph(new Set([4,5].map(i => g.getNodeById(i))))
        const child = g.getNodeById(7).subgraph
        g.createReroute([260,89], [...g.links.values()][0])
        child.createReroute([565,366], [...child.links.values()][0])
        const {workflow} = await app.graphToPrompt()
        return [workflow.extra.reroutes[0].id, workflow.definitions.subgraphs[0].reroutes[0].id]
    }""", original)
    for stage in ("edited", "branch", "child"):
        doc = json.loads((ROOT / f"target/compat-route-{stage}.json").read_text("utf8"))
        output = compare(page, folder, f"route-{stage}", doc)
        if stage == "child":
            assert output == reference["packed"]
            assert allocated == [doc["extra"]["reroutes"][0]["id"],
                                 doc["definitions"]["subgraphs"][0]["reroutes"][0]["id"]]
            print(f"route_ids parent={allocated[0]} child={allocated[1]} independent=match")
        else:
            assert output["5"]["inputs"]["source"] == ["1" if stage == "branch" else "2", 0]
    print("route_geometry=matched shared_prefix=matched child=matched")
    compare_route_migration(page, folder, original)
    promoted = json.loads((ROOT / "target/compat-promoted.json").read_text("utf8"))
    output = compare(page, folder, "promoted", promoted)
    assert output["7:4"]["inputs"]["left"] == 120
    compare_ports(page,folder,promoted)
    print("independent_subgraph_edits=4 matched promoted=120")
    native = json.loads((ROOT / "target/compat-native-model.json").read_text("utf8"))
    output = compare(page, folder, "native-model", native)
    assert output["8"]["inputs"]["lora_name"].endswith("蓝色 #2.safetensors")
    instance = json.loads((ROOT / "target/compat-instance-model.json").read_text("utf8"))
    output = compare(page, folder, "instance-model", instance)
    assert output["9:8"]["inputs"]["lora_name"] == "unit.safetensors"
    inline = json.loads((ROOT / "target/compat-inline.json").read_text("utf8"))
    output = compare(page, folder, "inline-edit", inline)
    assert output["2"]["inputs"]["prompt_5"] == "青山与海 (雾:1.15)"
    # 不给节点设置别名，验证中文界面上的默认标题也能精确往返。
    untitled = json.loads((ROOT / "examples/gradient.json").read_text("utf8"))
    for node in untitled["nodes"]:
        node.pop("title", None)
    compare(page, folder, "localized", untitled)


def compare_missing(page, folder):
    """故意留空四种插件。只检查原版注册表和文件回读，不排队这个不可执行的图。"""
    doc = json.loads((ROOT / "scripts/compat/missing.json").read_text("utf8"))
    saved = page.evaluate("""async doc => {
        await app.loadGraphData(doc, true, true)
        const types = Object.keys(window.LiteGraph.registered_node_types)
        const missing = doc.nodes.filter(n => !types.includes(n.type)).map(n => n.type)
        const workflow = app.graph.serialize()
        return JSON.parse(JSON.stringify({missing,workflow}))
    }""", doc)
    missing = set(saved["missing"])
    assert len(missing) == 4
    required = {n["type"] for n in doc["nodes"] if n["type"] in missing and n["mode"] not in (2, 4)}
    assert len(required) == 2

    def signature(workflow):
        return {n["id"]: (n["type"], n.get("mode", 0), n["properties"], n["widgets_values"])
                for n in workflow["nodes"] if n["type"] in missing}
    assert signature(doc) == signature(saved["workflow"]), "原版重存改变了未知节点"
    for i, workflow in enumerate([doc, saved["workflow"]]):
        path = folder / f"missing-{i}.json"
        path.write_text(json.dumps(workflow), "utf8")
        result = subprocess.run([EXE, path, "--check", "--server", BASE],
                                capture_output=True, encoding="utf8")
        assert result.returncode and "后端缺少节点" in result.stderr, result.stderr
        # Rust 的集合按字典序输出。只解析本合成图的 ASCII 类名。
        for key, wanted in [("missing", missing), ("required_missing", required)]:
            line = next(line for line in result.stdout.splitlines() if line.startswith(key + "="))
            assert line == f"{key}={len(wanted)} " + "{" + ", ".join(map(json.dumps, sorted(wanted))) + "}"
    print("missing_registry=4 required=2 original_and_resaved=match rejected_before_queue=true")


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("--edits", action="store_true", help="对照集成测试生成的编辑工作流，包括提示词、子图、端口和分线点")
    args = parser.parse_args()
    with sync_playwright() as pw, tempfile.TemporaryDirectory(dir=ROOT / "target") as td:
        browser = pw.chromium.launch(channel="msedge", headless=True,
                                     args=["--disable-gpu", "--disable-background-networking"])
        page = browser.new_page(viewport={"width": 1440, "height": 900})
        page.route("**/*", lambda r: r.continue_() if r.request.url.startswith(BASE + "/") else r.abort())
        page.goto(BASE + "/", wait_until="domcontentloaded")
        page.wait_for_function("""() => Boolean(window.app?.graph && window.app?.graphToPrompt
            && window.app?.loadGraphData && window.LiteGraph?.registered_node_types?.EmptyImage)""")
        for name in ["gradient", "batch", "video", "prompts", "subgraph", "reroutes", "routed-subgraph", "text-layout"]:
            doc = json.loads((ROOT / f"examples/{name}.json").read_text("utf8"))
            compare(page, Path(td), name, doc)
        # 具名副本故意按字母排序。比较完整端口和省略未连线控件的浏览器格式。
        doc = json.loads((ROOT / "examples/boundary-fields.json").read_text("utf8"))
        api = compare(page, Path(td), "boundary-fields", doc)
        host = doc["nodes"][1]
        assert api["2:6"]["inputs"]["width"] == 448 and api["2:6"]["inputs"]["height"] == 256
        assert api["2:7"]["inputs"]["value"] == host["widgets_values"][1]
        host["inputs"] = host["inputs"][:1]
        assert compare(page, Path(td), "boundary-compressed", doc) == api
        if args.edits:
            compare_edits(page, Path(td))
        compare_missing(page, Path(td))
        browser.close()


if __name__ == "__main__":
    main()


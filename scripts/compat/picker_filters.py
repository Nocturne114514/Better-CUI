"""核对 Rust 搜索索引与原版运行中的节点定义和 NodeSearchService。
只查询独立回环夹具，既不运行工作流，也不向页面注入用户文档。
"""
import json
import sys
from pathlib import Path

from playwright.sync_api import sync_playwright

BASE = "http://127.0.0.1:18189"
TARGET = Path(__file__).resolve().parents[2] / "target"


def main():
    rust = json.loads((TARGET / "nodebox-native.json").read_text("utf8"))
    with sync_playwright() as pw:
        browser = pw.chromium.launch(channel="msedge", headless=True,
                                     args=["--disable-gpu", "--disable-background-networking"])
        page = browser.new_page(locale="zh-CN")
        page.route("**/*", lambda route: route.continue_()
                   if route.request.url.startswith(BASE + "/") else route.abort())
        page.goto(BASE + "/", wait_until="domcontentloaded")
        page.wait_for_function("() => !!window.LiteGraph?.registered_node_types?.BCUI_UnitModel")
        # 自定义节点可先于整个目录注册。等待所有后端类可见，避免拿初始化中途的快照。
        page.wait_for_function("""names=>{
            const el=[...document.querySelectorAll("[data-v-app]")].find(e=>e.__vue_app__?.config.globalProperties.$pinia);
            const d=el?.__vue_app__.config.globalProperties.$pinia._s.get("nodeDef");
            const frequency=el?.__vue_app__.config.globalProperties.$pinia._s.get("nodeFrequency");
            return frequency?.isLoaded && d && names.every(name=>d.nodeDefsByName[name]);
        }""", arg=list(rust["nodes"]))
        data = page.evaluate("""queries=>{
            const appEl=[...document.querySelectorAll("[data-v-app]")]
              .find(e=>e.__vue_app__?.config.globalProperties.$pinia);
            const defs=appEl.__vue_app__.config.globalProperties.$pinia._s.get("nodeDef");
            const search=defs.nodeSearchService;
            const nodes=Object.fromEntries(defs.nodeDefs.map(n=>[n.name,
              [n.inputTypes,n.outputTypes,n.nodeSource.displayText,n.category,n.search_aliases??[],n.display_name]]));
            const results={};
            for (const q of queries) {
                const terms=q.split(" ");
                const filters=terms.filter(s=>/^[io]:/.test(s)).map(s=>{
                    const [k,value]=s.split(":");
                    return {filterDef:k==="i"?search.inputTypeFilter:search.outputTypeFilter, value};
                });
                const text=terms.filter(s=>!/^[io]:/.test(s)).join(" ");
                results[q]=search.searchNode(text,filters).map(n=>n.name);
            }
            return {nodes,results,visible:defs.visibleNodeDefs.map(n=>n.name)};
        }""", list(rust["queries"] | rust["search"] | rust["sweep"]))
        if sys.argv[1:] == ["--titles"]:
            # 仅同步隔离环境中内置节点的短显示名。插件、选项、文件路径和说明均不落盘。
            catalog = page.evaluate("async () => (await fetch('/object_info')).json()")
            labels = {}
            for name, meta in catalog.items():
                root = meta.get("python_module", "").split(".")[0]
                if root in ("nodes", "comfy_extras", "comfy_api_nodes"):
                    title = data["nodes"][name][5]
                    if title and title != (meta.get("display_name") or name):
                        labels[name] = title
            print(f"localized titles={len(labels)}")
            (TARGET / "searchqa-titles.json").write_text(
                json.dumps(labels, ensure_ascii=False, indent=2, sort_keys=True) + "\n", "utf8")
        browser.close()

    # 原版另有蓝图和本地节点，比较双方都来自 /object_info 的类。分类逐级核对中文显示路径。
    classes = set(rust["nodes"])
    if not classes or not classes.issubset(data["nodes"]):
        raise AssertionError("隔离服务与浏览器节点目录不一致")
    for slot, label in [(0, "input"), (1, "output"), (2, "source"),
                        (3, "category"), (4, "aliases"), (5, "display_name")]:
        different = []
        for name in classes:
            actual = rust["nodes"][name][slot]
            expected = data["nodes"][name][slot]
            if (actual != expected if slot in (2, 3, 5) else set(actual) != set(expected)):
                different.append((name, actual, expected))
        print(f"{label} classes={len(classes)} changed={len(different)}")
        if different:
            raise AssertionError(str(different[:3])[:350])
    # 过滤掉浏览器设置隐藏的类后，按集合比较类型筛选，别名比较首选项。
    visible = classes.intersection(data["visible"])
    native_visible = classes.intersection(rust["search"]["o:*"])
    print(f"visible={len(visible)} hidden={len(classes - visible)}")
    if native_visible != visible:
        raise AssertionError(sorted(native_visible ^ visible)[:5])
    for q, names in rust["queries"].items():
        actual = [n for n in names if n in visible]
        expected = [n for n in data["results"][q] if n in visible]
        if ":" in q:
            delta = set(actual) ^ set(expected)
            print(f"{q} matches={len(actual)} changed={len(delta)}")
            if delta or not actual:
                raise AssertionError((q, sorted(delta)[:3]))
        else:
            assert actual and expected and actual[0] == expected[0], q
            print(f"{q} first={actual[0]}")


    # 搜索存在中文标题覆盖率、插件脚本和额外端口检索等差异。逐项记录前五名，
    # 空结果也按顺序匹配，不能只在两个结果集合的交集里核对排序。
    first = top3 = top5 = full = 0
    rows = {}
    for q, names in rust["search"].items():
        actual = [n for n in names if n in classes]
        expected = [n for n in data["results"][q] if n in classes]
        first += actual[:1] == expected[:1]
        top3 += actual[:3] == expected[:3]
        top5 += actual[:5] == expected[:5]
        full += actual == expected
        rows[q] = [actual, expected]
        if actual[:1] != expected[:1]:
            print(f"{q} rust={actual[:1]} browser={expected[:1]}")
    print(f"rank cases={len(rows)} first={first} top3={top3} top5={top5} full={full}")
    # 固定用例做严格断言。另从整个可见目录派生错拼和中文前缀，报告更广的覆盖率。
    bad_fixed = [q for q, (a, b) in rows.items() if a != b]
    differences = {}
    for label in ("typo", "zh"):
        results = [(q, [n for n in names if n in classes],
                    [n for n in data["results"][q] if n in classes])
                   for q, names in rust["sweep"].items()
                   if q.isascii() == (label == "typo")]
        assert results, label
        top = sum(a[:1] == b[:1] for _, a, b in results)
        full = sum(a == b for _, a, b in results)
        both_empty = sum(not a and not b for _, a, b in results)
        print(f"sweep={label} cases={len(results)} first={top} full={full} both_empty={both_empty}")
        for q, a, b in results:
            if a != b:
                differences[q] = (a, b)
                print(f"{q} rust={a[:1]} browser={b[:1]} counts={len(a)}/{len(b)}")
    (TARGET / "searchqa-order.json").write_text(json.dumps(rows | differences, ensure_ascii=False), "utf8")
    if not rows or bad_fixed:
        raise AssertionError(bad_fixed[:10])


if __name__ == "__main__":
    main()

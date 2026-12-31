"""用原版前端检查 Rust 导出的图。仅加载合成图并对照，不排队。"""
import json
import tempfile
from pathlib import Path
from playwright.sync_api import sync_playwright
from compare import BASE, ROOT, compare
from stage_h3 import dense_parser


def verify_dense():
    # Rust 测试生成独立输入和结果。比较每一个选中层，不能只验证数量。
    parse = dense_parser()
    rows = json.loads((ROOT / "target/h3-dense.json").read_text("utf8"))
    failed = 0
    for raw, count, actual in rows:
        try:
            expected = sorted(parse(raw, count))
        except ValueError:
            expected = None
            failed += 1
        if expected != actual:
            raise ValueError((raw, count, actual, expected))
    print(f"h3_dense rows={len(rows)} invalid={failed} upstream=match")


def run():
    with sync_playwright() as pw, tempfile.TemporaryDirectory(dir=ROOT / "target") as temp:
        browser = pw.chromium.launch(channel="msedge", headless=True,
                                     args=["--disable-gpu", "--disable-background-networking"])
        page = browser.new_page()
        page.route("**/*", lambda route: route.continue_()
                   if route.request.url.startswith(BASE + "/") and "/prompt" not in route.request.url
                   else route.abort())
        page.goto(BASE + "/", wait_until="domcontentloaded")
        page.wait_for_function("() => !!window.app?.graph && !!window.LiteGraph?.registered_node_types?.SpectrumApplyMiniMaxH3")
        defaults = json.loads((ROOT / "target/h3-defaults.json").read_text("utf8"))
        # 空模型目录中的 null、种子后的策略和可选数据口位置都参与核对。
        actual = page.evaluate("""classes=>Object.fromEntries(classes.map(k=>{
            const n=LiteGraph.createNode(k);
            return [k,[n.title,n.inputs.map(p=>p.name),n.widgets.map(w=>[w.name,w.value])]];
        }))""", list(defaults))
        if defaults != actual:
            raise ValueError([k for k in defaults if defaults[k] != actual[k]])
        print(f"h3_defaults classes={len(actual)} widgets={sum(len(v[2]) for v in actual.values())} upstream=match")
        for case in ("base", "edited", "linked", "bypass"):
            p = ROOT / ("examples/h3-controls.json" if case=="base" else f"target/h3-{case}.json")
            doc = json.loads(p.read_text("utf8"))
            result = compare(page, Path(temp), "h3_" + case, doc)
            assert result["6"]["inputs"]["seed"] == 73
            assert "control_after_generate" not in result["6"]["inputs"]
            if case == "linked":
                assert result["4"]["inputs"]["enabled"] == ["8", 0]
                assert result["5"]["inputs"]["enabled"] == ["8", 0]
            if case == "bypass":
                assert "4" not in result and result["5"]["inputs"]["model"] == ["3", 0]
        browser.close()


if __name__ == "__main__":
    verify_dense()
    run()


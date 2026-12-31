"""用隔离服务中实际加载的原版键盘扩展校验共享测试数据，仅读写页面内的合成文本。"""
import json
from pathlib import Path
from playwright.sync_api import sync_playwright

BASE = "http://127.0.0.1:18189"


def main():
    cases = json.loads(Path(__file__).with_suffix(".json").read_text("utf8"))
    with sync_playwright() as pw:
        browser = pw.chromium.launch(channel="msedge", headless=True,
                                     args=["--disable-gpu", "--disable-background-networking"])
        page = browser.new_page()
        page.route("**/*", lambda r: r.continue_() if r.request.url.startswith(BASE + "/") else r.abort())
        page.goto(BASE + "/", wait_until="domcontentloaded")
        page.wait_for_function("() => Boolean(window.app?.graph && window.comfyAPI?.editAttention)")
        # 与工作流节点共用 window 上的键盘监听器。仅放置一个空的 textarea，
        # 不装载用户工作流，也不调用任何客户端自写的权重算法。
        page.evaluate("""() => {
            const el = document.createElement("textarea");
            el.id = "weight-test";
            el.style = "position:fixed;top:30px;left:50px;z-index:999999";
            document.body.appendChild(el);
        }""")
        field = page.locator("#weight-test")
        for number, (value, start, end, actions, expected) in enumerate(cases, 1):
            field.fill(value)
            # 测试数据和 Rust 使用 Unicode 字符序号，DOM selectionStart 使用 UTF-16。
            field.evaluate("""(el, range) => {
                const units = n => Array.from(el.value).slice(0, n).join('').length;
                el.setSelectionRange(units(range[0]), units(range[1]));
            }""", [start, end])
            for direction in actions:
                field.press("Control+ArrowUp" if direction == "+" else "Control+ArrowDown")
            actual = field.input_value()
            if actual != expected:
                raise AssertionError((number, expected, actual))
        print(f"browser_weight_cases={len(cases)} shortcuts={sum(len(row[3]) for row in cases)} matched")
        browser.close()


if __name__ == "__main__":
    main()

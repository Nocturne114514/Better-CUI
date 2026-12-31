"""只用内置示例与 Rust 事件测试创建的合成便签。验证原版重开、Markdown 语义与执行图。
不读取用户目录，不访问 Markdown 链接，不提交任务。
"""
import json
import tempfile
from html.parser import HTMLParser
from pathlib import Path

from playwright.sync_api import sync_playwright
from compare import BASE, ROOT, compare


class Markup(HTMLParser):
    """收集结构标签，不向页面注入任何 HTML。"""
    def __init__(self):
        super().__init__()
        self.tags = []

    def handle_starttag(self, tag, attrs):
        self.tags.append(tag)


def notes(workflow):
    return {str(n["id"]): (n["type"], n["widgets_values"][0]) for n in workflow["nodes"]
            if n["type"] in ("Note", "MarkdownNote")}


def inspect(page, td, name, path):
    doc = json.loads((ROOT / path).read_text("utf8"))
    reference = compare(page, td, name, doc)
    result = page.evaluate("""async () => {
        const graph = app.graph
        const html = []
        const values = []
        for (const n of graph._nodes) {
            if (!['Note','MarkdownNote'].includes(n.type)) continue
            const text = n.widgets[0].value
            values.push([String(n.id), n.type, text, n.isVirtualNode])
            if (n.type === 'MarkdownNote') {
                html.push(await app.extensionManager.renderMarkdownToHtml(text))
            }
        }
        return {doc: graph.serialize(), values, html}
    }""")
    expected = notes(doc)
    actual = {i: (kind, value) for i, kind, value, virtual in result["values"] if virtual}
    if expected != actual or expected != notes(result["doc"]):
        raise ValueError("便签内容或虚拟节点属性变化")
    if set(expected).intersection(reference):
        raise ValueError("便签进入执行图")
    markup = Markup()
    for html in result["html"]:
        markup.feed(html)
    if name == "notes" and not {"h1", "h2", "strong", "ol", "ul", "blockquote", "table",
                                "code", "pre", "a"}.issubset(markup.tags):
        raise ValueError(markup.tags)
    print(f"{name} virtual={len(actual)} widget=match resaved=match api_excluded=yes "
          f"markdown_tags={','.join(sorted(set(markup.tags)))}")


def main():
    with sync_playwright() as pw, tempfile.TemporaryDirectory(dir=ROOT / "target") as td:
        browser = pw.chromium.launch(channel="msedge", headless=True,
                                     args=["--disable-gpu", "--disable-background-networking"])
        page = browser.new_page()
        page.route("**/*", lambda r: r.continue_() if r.request.url.startswith(BASE + "/") else r.abort())
        page.goto(BASE + "/", wait_until="domcontentloaded")
        page.wait_for_function("""() => Boolean(window.app?.graph && window.app?.graphToPrompt
            && window.LiteGraph?.registered_node_types?.MarkdownNote
            && window.LiteGraph?.registered_node_types?.EmptyImage)""")
        inspect(page, Path(td), "notes", "examples/notes.json")
        inspect(page, Path(td), "edited", "target/notes-edit.json")
        browser.close()


if __name__ == "__main__":
    main()

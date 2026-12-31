"""在断网的 Edge 页面中调用固定版图库的原始选词、格式化和写入逻辑。"""
import json
import os
import subprocess
import tempfile
from hashlib import sha256
from pathlib import Path
from zipfile import ZipFile

from playwright.sync_api import sync_playwright

from compare import ROOT
from stage_board import SHA


def reference():
    archive = ROOT / "target/board-pinned.zip"
    if sha256(archive.read_bytes()).hexdigest() != SHA:
        raise ValueError("图库源码校验失败")
    with ZipFile(archive) as z:
        prefix = z.namelist()[0] + "js/"
        ui = z.read(prefix + "global/autocomplete_ui.js").decode().splitlines()
        cache = z.read(prefix + "global/autocomplete_cache.js").decode().splitlines()
        gallery = z.read(prefix + "danbooru_gallery/danbooru_gallery.js").decode().splitlines()
    # 从校验过的脚本提取完整函数，保留 UTF-16 选区和真实 input 事件。
    # 只运行构造参数的代码，网络请求、登录和本地存储都不进入测试。
    return """cases => cases.map(({before, after, tag, source, spaces, escape}) => {
        const uiSettings = {formatting:{replaceUnderscores:spaces,escapeBrackets:escape}};
        const inputElement=document.createElement("input");
        document.body.append(inputElement);
        const widget={inputElement, hide(){},
    """ + "\n".join([*gallery[3730:3741], *ui[195:201], ",", *ui[409:447]]) + """
        };
        inputElement.value=before+after;
        inputElement.setSelectionRange(before.length,before.length);
        const query=widget.lastQuery=widget.getLastWord(before);
        widget.selectSuggestion(tag);
        const text=inputElement.value, cursor=[...text.slice(0,inputElement.selectionStart)].length;
        inputElement.remove();
        const options={source,limit:20};
    """ + "\n".join([ui[230], *cache[323:328]]) + """
        const path=containsChinese ? 'search_chinese' : 'autocomplete_with_translation';
        return {word:query, text, cursor, url:'/danbooru_gallery/'+path+'?'+params};
    })"""


def main():
    with tempfile.TemporaryDirectory(dir=ROOT / "target") as tmp, sync_playwright() as pw:
        path = Path(tmp) / "hints.json"
        env = {**os.environ, "BETTER_CUI_HINT_CASES": str(path)}
        subprocess.run(["cargo", "test", "--release", "--locked", "--features", "metrics",
                        "gallery_hint_reference"], cwd=ROOT, env=env, check=True)
        cases = json.loads(path.read_text("utf8"))
        browser = pw.chromium.launch(channel="msedge", headless=True,
                                     args=["--disable-gpu", "--disable-background-networking"])
        page = browser.new_page(offline=True)
        result = page.evaluate(reference(), cases)
        browser.close()
        assert len(result) == len(cases) == 64
        for i, (rust, js) in enumerate(zip(cases, result)):
            for field in ("word", "text", "cursor", "url"):
                assert rust[field] == js[field], (i, field, rust[field], js[field])
        print("gallery_hints_browser cases=64 word=match insertion=match cursor=match params=match")


if __name__ == "__main__":
    main()

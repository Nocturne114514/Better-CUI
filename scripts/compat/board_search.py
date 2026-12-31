"""从已校验的插件包加载原版 JS 的标签转换、屏蔽和提示词函数。
仅在本机合成后端执行，禁止浏览器发出提交请求或跨站请求。
"""
import json
import os
import subprocess
import tempfile
from hashlib import sha256
from pathlib import Path
from zipfile import ZipFile

from playwright.sync_api import sync_playwright

from compare import BASE, ROOT, compare
from stage_board import SHA


def reference(filters=False):
    archive = ROOT / "target/board-pinned.zip"
    if sha256(archive.read_bytes()).hexdigest() != SHA:
        raise ValueError("请先执行 stage_board.py")
    with ZipFile(archive) as z:
        js = z.read(z.namelist()[0] + "js/danbooru_gallery/danbooru_gallery.js").decode().splitlines()
    if filters:
        # 原样使用插件的复位页码、UTC 日期、分级编码和 URLSearchParams。
        # 只提供控件输入，不运行 fetch，避免将未验证的筛选发送到外部站点。
        return r"""cases => cases.map(({filter:filterState,mask}) => {
            const searchValue = 'blue sky, tree \\(leaf\\)', uiSettings = {};
            let currentPage = 0;
            const getSelectedRatings = () => RATING_VALUES.filter((_, i) => mask & (1<<i));
        """ + "\n".join([js[592], *js[2373:2394], js[2412], *js[2455:2475]]) + """
            return Object.fromEntries(params);
        })"""
    # 沿用原始函数，提供分类复选框和格式选项的默认值，移除凭据、联网及其他 DOM 逻辑。
    pieces = [(594, 594), (2159, 2221), (2249, 2249), (2258, 2262), (2292, 2297),
              (2319, 2394), (3087, 3102)]
    code = "\n".join("\n".join(js[start - 1:end]) for start, end in pieces)
    return """async () => {
        const get = async name => (await fetch('/danbooru_gallery/'+name)).json();
        const currentBlacklist = (await get('blacklist')).blacklist;
        const {filter_tags: currentFilterTags, filter_enabled: filterEnabled} = await get('filter_tags');
        const temporaryTagEdits = {}, hydrateGelbooruPost = async post=>post;
        const formattingDropdown = {querySelector:()=>({checked:true})};
        const getSelectedPromptCategories = ()=>['copyright','character','general'];
    """ + code + r"""
        const params = new URLSearchParams({
            source:'danbooru','search[tags]':convertTagsToApiFormat('blue sky, tree \\(leaf\\)'),
            'search[rating]':'general',limit:'40',page:'1'
        });
        const posts = await get('posts?'+params);
        const chosen = new Map();
        for(const post of posts) {
            if(!isPostFiltered(post)) chosen.set(post.id,{
                post_id:String(post.id), prompt:await buildPromptForPost(post),
                image_url:getBestImageUrl(post,false)
            });
        }
        return [...chosen.values()];
    }"""


def main():
    with tempfile.TemporaryDirectory(dir=ROOT / "target") as tmp, sync_playwright() as pw:
        env = {**os.environ, "BETTER_CUI_TEST_SERVER": BASE, "BETTER_CUI_BOARD_CASES": tmp}
        subprocess.run(["cargo", "test", "--release", "--locked", "gallery_search_clicks_and_execution"],
                       cwd=ROOT, env=env, check=True)
        subprocess.run(["cargo", "test", "--release", "--locked", "boardfix_gallery_execution"],
                       cwd=ROOT, env=env, check=True)
        subprocess.run(["cargo", "test", "--release", "--locked", "gallery_filter_query_matrix"],
                       cwd=ROOT, env=env, check=True)
        cases = json.loads((Path(tmp) / "filters.json").read_text("utf8"))
        doc = json.loads((Path(tmp) / "board-search.json").read_text("utf8"))
        browser = pw.chromium.launch(channel="msedge", headless=True,
                                     args=["--disable-gpu", "--disable-background-networking"])
        page = browser.new_page()
        page.route("**/*", lambda r: r.continue_() if r.request.url.startswith(BASE + "/")
                   and "/prompt" not in r.request.url else r.abort())
        page.goto(BASE + "/", wait_until="domcontentloaded")
        page.wait_for_function("() => !!window.app?.canvas && !!LiteGraph?.registered_node_types?.DanbooruGalleryNode")
        params = page.evaluate(reference(filters=True), cases)
        assert len(cases) == len(params) == 80
        for i, (case, original) in enumerate(zip(cases, params)):
            assert case["params"] == original, f"filter case {i}"
        print("gallery_filter_browser cases=80 fields=6 dates=match ratings=match pages=match")
        expected = page.evaluate(reference())
        assert [p["post_id"] for p in expected] == ["101", "102"]
        api = compare(page, Path(tmp), "board-search", doc)
        assert json.loads(api["1"]["inputs"]["selection_data"])["selections"] == expected
        print("gallery_browser filtered=match order=match tags=match original_urls=match")
        # Rust 从扩展版空列表开始选图。对照组从原生固定版开始，只填入上游生成的第一项。
        fixed = json.loads((ROOT / "examples/board.json").read_text("utf8"))
        fixed["nodes"][0]["widgets_values"][0] = json.dumps(
            {"selections": expected[:1]}, ensure_ascii=False, separators=(",", ":"))
        converted = json.loads((Path(tmp) / "converted.json").read_text("utf8"))
        node = converted["nodes"][0]
        assert node["inputs"] == fixed["nodes"][0]["inputs"]
        assert node["widgets_values"] == fixed["nodes"][0]["widgets_values"]
        assert node["size"][1] == 938 and len(node["widgets_values_named"]) == 3
        native = compare(page, Path(tmp), "board-fixed-native", fixed)
        assert compare(page, Path(tmp), "board-converted", converted) == native
        print("boardfix_browser native=match converted=match resaved=match")
        browser.close()


if __name__ == "__main__":
    main()

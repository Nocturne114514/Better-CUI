"""隔离服务的图库网络替身。固定 ID 和内存 PNG，不请求外部资源。
由 stage_board.py 附在测试插件后，仅依赖同一模块的 _fetch_supported_media。
"""
from aiohttp import web
from server import PromptServer

routes = PromptServer.instance.routes


@routes.get("/danbooru_gallery/blacklist")
async def board_blacklist(request):
    return web.json_response({"blacklist": ["skip_me"]})


@routes.get("/danbooru_gallery/filter_tags")
async def board_filter(request):
    return web.json_response({"filter_tags": ["omit this"], "filter_enabled": True})


@routes.get("/danbooru_gallery/posts")
async def board_search(request):
    q = request.query
    source = q["source"]
    tags = q["search[tags]"]
    if source not in ("danbooru", "gelbooru") or q.get("search[rating]") != "general":
        raise web.HTTPBadRequest()
    if tags == "fixture_error":
        raise web.HTTPServiceUnavailable()
    if tags not in ("blue_sky tree_(leaf)", "id:101", "id:102"):
        return web.json_response([])
    if int(q["page"]) > 1:
        return web.json_response([])
    root = "https://cdn.donmai.us/" if source == "danbooru" else "https://img3.gelbooru.com/"
    def post(pid, name, caption):
        return dict(id=pid, source_site=source, rating="g", file_ext="png",
                    preview_file_url=root + "preview/" + name + ".png",
                    file_url=root + "original/" + name + ".png",
                    tag_string_artist="artist", tag_string_meta="metadata",
                    tag_string_copyright="test_series", tag_string_character="",
                    tag_string_general=caption + " omit_this test_series", md5="abcd")
    pair = [post(101, "sky", "blue_sky"), post(102, "leaf", "tree_(leaf)")]
    if tags.startswith("id:"):
        assert q["force_public_detail"] == "1"
        # 上游 site_adapters.py 的详情会明确清除列表记录上的仅预览标记。
        return web.json_response([dict(p, _gelbooru_preview_only=False)
                                  for p in pair if str(p["id"]) == tags[3:]])
    if source == "gelbooru":
        for p in pair:
            p.update(_gelbooru_preview_only=True, file_url="", tag_string_general="")
    return web.json_response([pair[0], post(103, "blocked", "SKIP_ME"), pair[1],
                              dict(pair[0], id=104, file_ext="mp4"), pair[1]])


@routes.get("/danbooru_gallery/image_proxy")
async def board_thumb(request):
    url = request.query["url"].split("?")[0]
    urls = {f"https://{host}/preview/{name}.png": name
            for host in ("cdn.donmai.us", "img3.gelbooru.com") for name in ("sky", "leaf")}
    if url not in urls:
        raise web.HTTPNotFound()
    return web.Response(body=_fetch_supported_media("fixture:" + urls[url]), content_type="image/png")

# 查询接口只响应下方测试词，不联网。故意让旧词慢于输入，检查过期结果处理。
@routes.get("/danbooru_gallery/autocomplete_with_translation")
@routes.get("/danbooru_gallery/search_chinese")
async def board_suggest(request):
    import asyncio
    q = request.query
    if set(q) != {"source", "limit", "query"} or q["source"] not in ("danbooru", "gelbooru") or q["limit"] != "20":
        raise web.HTTPBadRequest()
    if request.path.endswith("/search_chinese"):
        return web.json_response({"success": True, "results": [
            {"english": "blue_sky", "chinese": "蓝天", "post_count": 128},
            {"tag": "sky_blue", "translation_cn": "天蓝色", "post_count": 17}
        ] if q["query"] == "蓝天" else []})
    if q["query"] == "slow":
        await asyncio.sleep(.65)
        return web.json_response(["obsolete_result"])
    if q["query"] == "err":
        raise web.HTTPServiceUnavailable()
    tags = [{"tag": "tree_(leaf)", "translation": "树叶", "post_count": 802},
            {"name": "tree_line", "count": 61}]
    return web.json_response(tags if q["query"] == "tre" else [])

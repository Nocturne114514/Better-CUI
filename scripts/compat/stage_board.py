"""只取工作流记录版本的声明、选图解析和浏览器序列化控件。
不加载站点接口、用户配置和联网逻辑。合成图的两个媒体标识在内存中生成 PNG。
"""
import ast
from hashlib import sha256
from pathlib import Path
from urllib.request import urlopen
from zipfile import ZipFile

ROOT = Path(__file__).resolve().parents[2] / "target"
REV = "bd310af9b292da7a5b491c7b3c485d560a4857cf"
SHA = "081055342e58e969e9d71b77fe5fa9ea57d6dc5eaf0809be0a0d28fab37e7c1c"
DEST = ROOT / "comfy-test/custom_nodes/better_board_fixture"
HEADER = '''import io, json, logging
import torch
import numpy as np
from PIL import Image
logger = logging.getLogger(__name__)
WEB_DIRECTORY = "./web"

def _fetch_supported_media(name):
    colors = {"fixture:sky": "#508dcc", "fixture:leaf": "#4b9664"}
    for host in ("cdn.donmai.us", "img3.gelbooru.com"):
        for color in ("sky", "leaf"):
            if name == "https://" + host + "/original/" + color + ".png":
                name = "fixture:" + color
    with io.BytesIO() as buf:
        Image.new("RGB", (64, 48), colors[name]).save(buf, format="PNG")
        return buf.getvalue()
'''


def stage():
    if not (ROOT / "comfy-test/main.py").exists() or not DEST.resolve().is_relative_to(ROOT):
        raise SystemExit("请先准备独立测试环境")
    path = ROOT / "board-pinned.zip"
    if not path.exists():
        with urlopen(f"https://codeload.github.com/Aaalice233/ComfyUI-Danbooru-Gallery/zip/{REV}", timeout=60) as r:
            data = r.read(16 << 20)
        if sha256(data).hexdigest() != SHA:
            raise ValueError("下载校验失败")
        path.write_bytes(data)
    if sha256(path.read_bytes()).hexdigest() != SHA:
        raise ValueError("上游内容校验失败")
    with ZipFile(path) as z:
        prefix = z.namelist()[0]
        py = ast.parse(z.read(prefix + "py/danbooru_gallery/danbooru_gallery.py"))
        js = z.read(prefix + "js/danbooru_gallery/danbooru_gallery.js").decode().splitlines()
    cls, = [n for n in py.body if getattr(n, "name", "") == "DanbooruGalleryNode"]
    cls.body = [n for n in cls.body if n.lineno < 1792]
    names = [n for n in py.body if n.lineno >= 1902 and
             (getattr(n, "name", "") in ("get_node_class_mappings", "get_node_display_name_mappings")
              or (isinstance(n, ast.Assign) and getattr(n.targets[0], "id", "").startswith("NODE_")))]
    assert len(names) == 4
    # 原版隐藏控件、序列化标志与 DOM 占位，省略 UI 事件及远程资源初始化。
    web = js[:2] + js[12:16] + js[55:94] + js[176:179] + ["};}}});"]
    (DEST / "web").mkdir(parents=True, exist_ok=True)
    (DEST / "web/selection.js").write_text("\n".join(web), "utf8")
    routes = Path(__file__).with_name("board_routes.py").read_text("utf8")
    (DEST / "__init__.py").write_text(HEADER + "\n\n".join(map(ast.unparse, [cls, *names])) + "\n\n" + routes, "utf8")


if __name__ == "__main__":
    stage()

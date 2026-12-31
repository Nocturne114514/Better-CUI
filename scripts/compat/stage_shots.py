"""隔离后端专用分镜路由。保留原版检测、帧率映射和 HTTP 参数处理。
视频路径只允许指向项目内置合成文件的同字节上传副本，禁止传入任意本地路径。
"""
import ast
from pathlib import Path
from stage_director import ROOT, sources


def build():
    src = sources()
    # 只换掉依赖完整插件的导入。检测算法、异常处理和响应都来自固定版本。
    shot = src["lib/shot_detect.py"].replace("    from .video_io import resolve_video_path", "")
    module = ast.parse(src["director/http_routes.py"])
    handler = next(node for node in module.body
                   if isinstance(node, ast.AsyncFunctionDef) and node.name == "minimax_detect_shots")
    handler.body = [node for node in handler.body if not isinstance(node, ast.ImportFrom)]
    code = shot + """
from pathlib import Path
from aiohttp import web
from server import PromptServer
import folder_paths

def resolve_video_path(item):
    name = item["videoFile"]
    if name not in ("shot-demo.mp4", "timing.mp4", "timing-b.mp4") or item["subfolder"] or item["type"] != "input":
        raise ValueError("Fixture inputs only")
    parent = Path(folder_paths.get_input_directory()).resolve()
    path = parent / name
    expected = Path(__file__).resolve().parents[4] / "examples" / name
    if path.resolve() != path or path.stat().st_size > 1048576 or path.read_bytes() != expected.read_bytes():
        raise ValueError("Unexpected fixture contents")
    return str(path)

NODE_CLASS_MAPPINGS = {}
""" + ast.unparse(handler) + """
PromptServer.instance.routes.post("/minimax/director/detect_shots")(minimax_detect_shots)
"""
    compile(code, "shots", "exec")
    return code


if __name__ == "__main__":
    folder = ROOT / "comfy-test/custom_nodes/better_shot_fixture"
    path = folder / "__init__.py"
    if path.resolve() != path or not folder.parent.is_dir():
        raise ValueError(folder)
    data = build()
    folder.mkdir(exist_ok=True)
    if path.exists():
        if path.read_text("utf8") != data.replace("\r\n", "\n"):
            raise ValueError("Existing fixture differs")
    else:
        with path.open("x", encoding="utf8", newline="\n") as f:
            f.write(data)


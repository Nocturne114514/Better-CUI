"""仅给 target 下的隔离服务安装 Easy Seed 和 RTX 控件声明。

旧版 RTX 用注册表发布包，新版按工作流中的提交选择。只提取枚举和
define_schema，拒绝执行超分，避免测试服务下载 SDK、使用显卡或伪造输出。
"""
import ast
import hashlib
import io
import urllib.request
import zipfile
from pathlib import Path

TARGET = Path(__file__).resolve().parents[2] / "target"
CACHE = TARGET / "plugin-check"
NODES = TARGET / "comfy-test/custom_nodes"
EASY = "https://raw.githubusercontent.com/yolain/ComfyUI-Easy-Use/"
RTX = "https://raw.githubusercontent.com/Comfy-Org/ComfyUI_Nvidia_VFX_Nodes/"
V013 = "https://cdn.comfy.org/comfyui/comfyui_nvidia_rtx_nodes/0.1.3/node.zip"


def read(name, url, digest):
    """可以使用同一份本地缓存离线重建。校验通过前不写入或执行下载内容。"""
    path = CACHE / name
    if path.exists():
        data = path.read_bytes()
    else:
        with urllib.request.urlopen(url, timeout=30) as response:
            data = response.read()
        if url == V013:
            with zipfile.ZipFile(io.BytesIO(data)) as archive:
                data = archive.read("__init__.py")
    if hashlib.sha256(data).hexdigest() != digest:
        raise ValueError(f"校验失败 {name}")
    path.write_bytes(data)
    return ast.parse(data)


def extract(tree, name):
    result, = (n for n in tree.body if isinstance(n, ast.ClassDef) and n.name == name)
    return result


def seed():
    # 两个工作流版本应该产生相同的节点参数、接口、种子上限与执行函数。
    versions = [
        ("easy", "b0b47ca1372117fce575d9e744655344ebff6bef",
         "4cea9f85825162015840396fa33cadcb81d749e6c84f46d56bab3063dfbe8542",
         "fb15fb7739f7df0ac8c0c456ff92b408425af3fd0bfaf34cb8f31dc627107e4e"),
        ("easy2", "b6deb5f5155fd400b20cce7f8644a61efdcbe098",
         "f2ec77d14178bcc2def5a5eddb9629a638deb79518871f98fa54eec4361eb78c",
         "c1dd81f73ef0803792e40dd803ff4be8defb4b60369e79738f69a3534f77a16c"),
    ]
    sources = []
    for prefix, rev, code, config in versions:
        url = EASY + rev + "/py/"
        tree = read(prefix + "_py_nodes_seed.py", url + "nodes/seed.py", code)
        cfg = read(prefix + "_py_config.py", url + "config.py", config)
        limit, = (n for n in cfg.body if isinstance(n, ast.Assign)
                  and any(getattr(t, "id", "") == "MAX_SEED_NUM" for t in n.targets))
        sources.append(ast.unparse(limit) + "\n" + ast.unparse(extract(tree, "easySeed")))
    if sources[0] != sources[1]:
        raise ValueError("两版 easySeed 声明不同")
    return sources[0] + '\nNODE_CLASS_MAPPINGS = {"easy seed": easySeed}\n'


def rtx():
    old = read("rtx_v013.py", V013, "185aa7648151904a1741237f54a186bd19647172d78cdfe4e598aef726314252")
    new = read("rtx___init__.py", RTX + "38d790ded00650681fa3645362efe28c8560cf40/__init__.py",
               "06a883d3c48f560503b7fc1b70c9f926d65037526f330f06078fa475b5f895e0")
    parts = ["from enum import Enum", "from comfy_api.latest import ComfyExtension, io",
             ast.unparse(extract(old, "UpscaleType")), ast.unparse(extract(new, "ImageEncodingType")),
             # 没有 SDK 时仅让新旧版本共有的四档参与合成图对照。
             "VSR_QUALITY_OPTIONS = ['LOW','MEDIUM','HIGH','ULTRA']"]
    for tree in (old, new):
        node = extract(tree, "RTXVideoSuperResolution")
        node.body = [n for n in node.body if getattr(n, "name", "") == "define_schema"]
        if tree is new:
            # 同一个测试进程并列两版，后者改用仅测试用的类型名。
            node.name = "BetterTestRTXNew"
            for n in ast.walk(node):
                if isinstance(n, ast.keyword) and n.arg == "node_id":
                    n.value = ast.Constant(node.name)
        parts.append(ast.unparse(node) + """
    @classmethod
    def execute(cls, **kwargs):
        raise RuntimeError("Schema-only test fixture. GPU execution is unavailable.")
""")
    parts.append("""
class Controls(ComfyExtension):
    async def get_node_list(self):
        return [RTXVideoSuperResolution, BetterTestRTXNew]

async def comfy_entrypoint():
    return Controls()
""")
    return "\n\n".join(parts)


if __name__ == "__main__":
    if not (NODES.parent / "main.py").is_file():
        raise SystemExit("需要独立测试服务")
    CACHE.mkdir(exist_ok=True)
    for name, source in [("better_seed_fixture", seed()), ("better_rtx_schema", rtx())]:
        folder = NODES / name
        if not folder.resolve().is_relative_to(TARGET):
            raise SystemExit("测试目录不能指向用户插件")
        folder.mkdir(exist_ok=True)
        (folder / "__init__.py").write_text(source, "utf8")
        print("staged", name)


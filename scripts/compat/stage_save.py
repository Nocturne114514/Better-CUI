"""为独立测试服务安装保存、通知和字面量节点。仅在 target 下写入。
保留原版图像保存方法与 JS，跳过模型扫描、索引和对真实元数据服务的依赖。
"""
import ast
from hashlib import sha256
from pathlib import Path
from urllib.request import urlopen

ROOT = Path(__file__).resolve().parents[2]
LM = "willmiao/ComfyUI-Lora-Manager/6d3f82976fd140499bcb000a3c078dbd31d98898/"
NT = "pythongosssss/ComfyUI-Custom-Scripts/609f3afaa74b2f88ef9ce8d939626065e3247469/"
LIT = "M1kep/ComfyLiterals/bdddb08ca82d90d75d97b1d437a652e0284a32ac/"


def read(name, url, digest):
    cache = ROOT / "target" / ("save-ref-" + name)
    if cache.is_file():
        data = cache.read_bytes()
    else:
        with urlopen("https://raw.githubusercontent.com/" + url, timeout=30) as response:
            data = response.read()
    if sha256(data).hexdigest().upper() != digest:
        raise ValueError(name)
    return data.decode("utf8")


def main():
    folder = ROOT / "target/comfy-test/custom_nodes/better_save_fixture"
    if not folder.parent.is_dir() or not (folder / "web").resolve().is_relative_to(ROOT / "target"):
        raise RuntimeError("请先准备隔离服务")
    save = read("save_image.py", LM+"py/nodes/save_image.py", "A75D7519CF5619A7CA3FF42E1E0144F4F805109BE1695AA3701E583741311044")
    notify = read("system_notification.py", NT+"py/system_notification.py", "7F83DFBAB98528E86FE7742A2367C33081DEB8F4E32D2BD7AB4AB55C20C5D0C9")
    literals = read("literals.py", LIT+"nodes.py", "10E60E8520E8477326201E26D2E2C1FCC6F7CE519C5401A591050552E6E5203C")
    output = read("output.js", LM+"web/comfyui/save_image_extra_output.js", "1673EE6A736F250B61FC565145BD968FB0D81B1A86BCBE40B370E666D8F742A4")
    utils = read("utils.js", LM+"web/comfyui/utils.js", "A2D18B659969CE7171861380BAAB007DBCA3C9CF2EA68FC550E787D28A4F8F5D")
    # 此插件的 any 覆盖了内建函数，单独放置模块以免影响图像编码。
    # 只跑合成图，不连接真实索引服务。保留原始 PIL 编码、EXIF 和文件路径逻辑。
    body = "\n".join(line for line in save.splitlines() if not line.startswith("from .."))
    for node in ast.parse(literals).body:
        if isinstance(node, ast.ClassDef) and node.name in {"IntLiteral", "FloatLiteral", "StringLiteral"}:
            body += "\n\n" + ast.unparse(node)
    body += """
from .notification import NODE_CLASS_MAPPINGS, NODE_DISPLAY_NAME_MAPPINGS


def get_metadata():
    return {}


class MetadataProcessor:
    @staticmethod
    def to_dict(raw, index):
        return raw


NODE_CLASS_MAPPINGS.update({SaveImageLM.NAME: SaveImageLM, "String": StringLiteral,
                           "Int": IntLiteral, "Float": FloatLiteral})
WEB_DIRECTORY = "./web"
"""
    web = folder / "web"
    web.mkdir(parents=True, exist_ok=True)
    (folder / "notification.py").write_text(notify, "utf8")
    (folder / "__init__.py").write_text(body, "utf8")
    # 上游 utils 的前 188 行包含本插件所需的图遍历、控件查找与回调。
    # 不加载补全或索引服务。通知 JS 不注册，避免无头回归触发桌面权限弹框。
    js = "\n".join(line for line in utils.splitlines()[:188] if "import { AutoComplete }" not in line)
    (web / "utils.js").write_text(js, "utf8")
    (web / "save_image_extra_output.js").write_text(output, "utf8")


if __name__ == "__main__":
    main()

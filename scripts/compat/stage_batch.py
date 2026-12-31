"""按本机图记录的版本提取批量读图、保存、调色、放大及缓存控制节点。
只写项目测试环境。WAS 的目录和数据库在独立工作区，缓存控制只注册声明。
"""
import ast
import hashlib
import io
from pathlib import Path
from urllib.request import urlopen
from zipfile import ZipFile

ROOT = Path(__file__).resolve().parents[2] / "target"
DEST = ROOT / "comfy-test/custom_nodes/better_batch_fixture"
SESQUI = "https://raw.githubusercontent.com/LoganBooker/SesquiLSR/821e6db7412089f2a5c0a106c42d3c1a396b9515/"


def checked(name, url, expected):
    path = ROOT / ("batch-" + name.replace("/", "-"))
    if path.exists():
        data = path.read_bytes()
    else:
        with urlopen(url, timeout=90) as res:
            data = res.read(64 << 20)
    if hashlib.sha256(data).hexdigest() != expected:
        raise ValueError("上游文件校验失败 " + name)
    return data


def select(data, names, schema_only=False):
    """只复制白名单定义。缓存控制不得在测试期间卸载后端模型。"""
    out = []
    wanted = set(names.split())
    for item in ast.parse(data).body:
        if getattr(item, "name", None) not in wanted:
            continue
        if schema_only:
            for method in item.body:
                if isinstance(method, ast.FunctionDef) and method.name in ("empty_cache", "purge_vram_v2"):
                    method.body = ast.parse('raise RuntimeError("schema only")').body
        out.append(ast.unparse(item))
        wanted.remove(item.name)
    if wanted:
        raise ValueError(wanted)
    return "\n\n".join(out)


def stage():
    if not (ROOT / "comfy-test/main.py").exists() or not DEST.resolve().is_relative_to(ROOT):
        raise ValueError("需要项目隔离环境")
    DEST.mkdir(parents=True, exist_ok=True)
    # 放大器和两个检查点来自同一提交。限制模型查找到本次校验的本地目录。
    for name, digest in {
        "sesqui_lsr/__init__.py": "f87f2212747efbbfe4fc43c5a2bc7beb870b1fd9c36d16b9a092eb68d7c41eac",
        "sesqui_lsr/inference_adaptors.py": "75e8db7db48a61cd91735be5642fc169291dce8c370025d3f2db01ae60d45c11",
        "sesqui_lsr/upscaler.py": "f10d975148cbd6678fe33b0ef6dc5c48bde4797d682b45bcb63dbe940e1cf281",
        "models/upscaler_SDXL.safetensors": "392c0e36fc0389a170cf6c1682556972d91d750c31aa392cdad1b13cad4e18e4",
        "models/upscaler_Flux2.safetensors": "f385ff2250b3f2c72ad422768558414d617b9a006cc0b1ce37a296cc99d17177",
    }.items():
        path = DEST / name
        path.parent.mkdir(exist_ok=True)
        if not path.exists() or hashlib.sha256(path.read_bytes()).hexdigest() != digest:
            path.write_bytes(checked(name, SESQUI + name, digest))
    source = checked("sl.py", SESQUI + "nodes.py",
                     "e980c85666d1ede2bd507a95e781739c069c897f86678d5e4648f96072d4d7b2").decode()
    source = source[:source.index("def _find_model")] + (
        "def _find_model(filename):\n    return _node_dir / 'models' / filename\n\n"
    ) + source[source.index("def _load_model"):]
    (DEST / "sesqui_nodes.py").write_text(source, "utf8")

    def module(name, url, sha, path):
        with ZipFile(io.BytesIO(checked(name, url, sha))) as z:
            return z.read(path)

    was = module("was.zip", "https://cdn.comfy.org/drltdata/was-ns/3.0.1/node.zip",
                 "5fea76bd408e649dfc521ffeccd75bd60d82589074dffe0d0fa5b2d0370faf9f", "WAS_Node_Suite.py")
    easy = module("easy.zip", "https://cdn.comfy.org/yolain/comfyui-easy-use/1.3.5/node.zip",
                  "5336769503462667cd986b7a5e0ad5e8e062888def2df90451ff2c882ba3f1b6", "py/nodes/logic.py")
    layer = module("layer.zip", "https://cdn.comfy.org/chflame163/comfyui_layerstyle/2.0.40/node.zip",
                   "64631d964adba221f50d9febeadc000586ceecb4e3abd6ed6124c63bda4f5a61", "py/purge_vram.py")
    kj = checked("kj.py", "https://raw.githubusercontent.com/kijai/ComfyUI-KJNodes/ab72eda7ffad6280422d71ab7d54d3fb87c0ba18/nodes/image_nodes.py",
                 "a37c85908938f2dc28bf5b31308abcaa9bfbb6d9c094b671bc0084ab1a996017")
    body = Path(__file__).with_name("batch_fixture.py.in").read_text("utf8")
    parts = [select(was, "pil2tensor get_sha256 TextTokens WAS_Load_Image_Batch WAS_Text_Save WAS_Text_Concatenate"),
             select(kj, "ColorMatchV2"), select(easy, "cleanGPUUsed", True),
             select(layer, "PurgeVRAM_V2", True)]
    (DEST / "__init__.py").write_text(body.replace("# INSERT_UPSTREAM", "\n\n".join(parts)), "utf8")


if __name__ == "__main__":
    stage()

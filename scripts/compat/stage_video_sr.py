"""只给项目内的隔离服务安装两个固定版本。ReCaVSR 使用原版节点，
RIFE 保留插帧实现和网络，只允许本地校验过的 4.9 权重并限制为权重读取。
"""
import ast
from hashlib import sha256
from pathlib import Path
from urllib.request import urlopen

BASE = Path(__file__).resolve().parents[2]
TARGET = BASE / "target"
NODES = TARGET / "comfy-test/custom_nodes"
RECA = "https://raw.githubusercontent.com/PedroMarinhoDev/ComfyUI-ReCaVSR/831769467c89b35ee47926189ac8189be63883d1/"
RIFE = "https://raw.githubusercontent.com/Fannovel16/ComfyUI-Frame-Interpolation/26545cc2dd95bc3d27f056016300673bdeee78f5/"
WEIGHT = "https://github.com/Fannovel16/ComfyUI-Frame-Interpolation/releases/download/models/rife49.pth"
DIGEST = "e55fd00f3cc184e3c65961f4bb827a9da022e78eed36b055242c0ac30000d533"
RECA_FILES = {
    "nodes.py": "e64b593786681ed170a5a342ccc8ff9ece475fc23fe05b5667a572009ba8d450",
    "recavsr/video_io.py": "efdda06dd970c8755aa364b8297c27cab103ae35ee8e8bdd51c86424d533f64b",
    "recavsr/session.py": "c2e5fffc7d68e5728db29d20a1b353f5aac492267b73cfd1a1f1236b8d96f945",
    "LICENSE": "e57f1c320b8cf8798a7d2ff83a6f9e06a33a03585f6e065fea97f1d86db84052",
    "__init__.py": "bd98e29946a0aed066bdd470582196d31cb5427941a150a6aa3632b45b12047f",
    "recavsr/__init__.py": "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855",
    "recavsr/attention.py": "ed578e979a3b1857dc7bfedbd3a52e2d61e2771cd92a16c3745b2f689e1786b7",
    "recavsr/cache.py": "3d4270ee9e3243932514d11f94e3dad5549b807bc89539159ddade0f9d99cd36",
    "recavsr/dit.py": "ed9c9e7dd6efd8b3146c210c4e34578001ee1b7bf9efff433ca6a37237791f3a",
    "recavsr/flashdecoder.py": "1db907d6266ba949107a581910f2ae5362d0682f23ec5da9be6f6b1402b15fd6",
    "recavsr/loader.py": "f525151cc0b2d01e81b7fe5c4a1bdad388060f7471c195ba715536372a02b3f3"
}
RIFE_FILES = {
    "vfi_models/rife/__init__.py": "416616e737e6bafb62b6df83eeb9829377fa45a2e2c403f4d818d8ce9dd9b11d",
    "vfi_models/rife/rife_arch.py": "1cb6a4ef8f38b12cbfc260df4f8656a92e5c89f0e764b8f2339beb411147311c",
    "vfi_utils.py": "078d1c7fbc9a4914527f19c1b61c35af31cb5b4754b15dc3d0e50195ab9b889a"
}


def checked(url, digest, path):
    """重跑优先使用已安装的同版文件。校验失败不写入，禁止跟随目标上的链接。"""
    if not path.resolve().is_relative_to(TARGET) or path.resolve() != path:
        raise ValueError("unexpected path")
    if path.is_file() and sha256(path.read_bytes()).hexdigest() == digest:
        return path.read_bytes()
    with urlopen(url, timeout=90) as r:
        data = r.read(32 << 20)
    if sha256(data).hexdigest() != digest:
        raise ValueError(url)
    return data


def write(path, data):
    if not path.resolve().is_relative_to(NODES) or path.resolve() != path:
        raise ValueError("unexpected destination")
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_bytes(data)


def main():
    if not NODES.is_dir() or NODES.resolve() != NODES:
        raise ValueError("需要独立测试服务")
    rec = NODES / "better_reca_fixture"
    for name, digest in RECA_FILES.items():
        data = checked(RECA + name, digest, rec / name)
        if name == "recavsr/attention.py":
            # 无 Triton 时上游只定义 triton，而 flashdecoder 仍导入 tl。
            # 补齐未启用分支的空标志，不改变模型运算或输入声明。
            assert data.count(b"    triton = None") == 1
            data = data.replace(b"    triton = None", b"    triton = tl = None")
        write(rec / name, data)
    rife = NODES / "better_rife_fixture"
    w = rife / "rife49.pth"
    write(w, checked(WEIGHT, DIGEST, w))
    # 只保留预处理、后处理和可选跳帧状态。移除原来的下载器和其他模型注册。
    utils = checked(RIFE+"vfi_utils.py", RIFE_FILES["vfi_utils.py"], rife / "vfi_utils.py")
    keep = {"preprocess_frames", "postprocess_frames", "InterpolationStateList"}
    parts = [ast.unparse(n) for n in ast.parse(utils).body if getattr(n, "name", "") in keep]
    assert len(parts) == 3
    helper = """import typing
import einops
from pathlib import Path
from hashlib import sha256

def load_file_from_github_release(model_type, ckpt_name):
    if ckpt_name != "rife49.pth":
        raise ValueError("only the pinned RIFE 4.9 weights are installed")
    path = Path(__file__).with_name(ckpt_name)
    if sha256(path.read_bytes()).hexdigest() != %r:
        raise ValueError("unexpected RIFE checkpoint")
    return str(path)
""" % DIGEST
    write(rife / "vfi_utils.py", (helper + "\n".join(parts)).encode())
    for name, digest in RIFE_FILES.items():
        if name == "vfi_utils.py":
            continue
        path = rife / Path(name).name
        code = checked(RIFE + name, digest, path)
        if path.name == "__init__.py":
            assert code.count(b"weights_only=False") == code.count(b"from vfi_utils import") == 1
            code = code.replace(b"weights_only=False", b"weights_only=True")
            code = code.replace(b"from vfi_utils import", b"from .vfi_utils import")
            code += b'\nNODE_CLASS_MAPPINGS = {"RIFE VFI": RIFE_VFI}\n'
        write(path, code)


if __name__ == "__main__":
    main()

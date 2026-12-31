"""准备 H3 控件对照。验证上游版本，仅取节点声明和纯解析函数。
隔离服务不执行权重加载、显存管理或推理。使用标准 CLIP 目录和一个空 GGUF 目录。
"""
import ast
import hashlib
import io
from pathlib import Path
from urllib.request import urlopen
from zipfile import ZipFile

ROOT = Path(__file__).resolve().parents[2] / "target"
DEST = ROOT / "comfy-test/custom_nodes/better_h3_fixture"
PINS = {
    "sol": ("Saganaki22/ComfyUI-sol-attn", "930a4d6e432ff8b8ed5e30ff2f72519b92d69bdf",
            "169fbec753b1e59b55c86c5db0922a0aacd4a21fd83fd454f94e5edbc035f082",
            "minimax.py", ["MiniMaxH3FusedModulation", "MiniMaxH3ChunkFeedForward",
                           "MiniMaxH3MemoryEfficientSolAttentionPatch"]),
    "spectrum": ("xmarre/ComfyUI-Spectrum-MiniMax-H3", "120d72e2f48b781235b34149e39bbdf0f1317d82",
                 "8de87b3f3647e7fa88d0ffbd3ebd719a9cac3ec63f99b5a20634c685d721aba9",
                 "comfyui_spectrum_h3/nodes.py", ["SpectrumApplyMiniMaxH3"]),
    "reserved": ("ZhiHui6/zhihui_nodes_comfyui", "3d7fb9c2f8a2c3bce24b39979b0188894f98212c",
                 "1820e8ff3826f26ed8233567f33227f67c36b60150cf03440292b096558fd7ba",
                 "Nodes/ReservedVRAMSetter.py", ["ReservedVRAMSetter"]),
    "gguf": ("city96/ComfyUI-GGUF", "6ea2651e7df66d7585f6ffee804b20e92fb38b8a",
             "aad273a0b774684285b4496f6edff7e2293bd29d71ef89926d6861bfdf4947ac",
             "nodes.py", ["CLIPLoaderGGUF"]),
}


def source(key):
    repo, revision, digest, file, _ = PINS[key]
    archive = ROOT / f"h3-{key}.zip"
    if archive.exists():
        data = archive.read_bytes()
    else:
        with urlopen(f"https://codeload.github.com/{repo}/zip/{revision}", timeout=45) as r:
            data = r.read(32 << 20)
    if hashlib.sha256(data).hexdigest() != digest:
        raise ValueError(key)
    with ZipFile(io.BytesIO(data)) as z:
        return ast.parse(z.read(z.namelist()[0] + file))


def dense_parser():
    # 与 Rust 独立对照。只取纯函数，不导入 Triton 或其运行时。
    parser, = (n for n in source("sol").body if getattr(n, "name", "") == "_parse_dense_blocks")
    import re
    namespace = {"re": re}
    exec(ast.unparse(parser), namespace)
    return namespace[parser.name]


def stage():
    if not (ROOT / "comfy-test/main.py").is_file() or not DEST.resolve().is_relative_to(ROOT):
        raise RuntimeError("需要项目隔离环境")
    pieces = ['''import nodes, folder_paths
folder_paths.folder_names_and_paths.setdefault("clip_gguf", ([], {".gguf"}))
any_type = "*"

def disabled(*args, **kwargs):
    raise RuntimeError("H3 control comparison only")
''']
    all_names = []
    for key, (*_, names) in PINS.items():
        tree = source(key)
        for name in names:
            cls, = (n for n in tree.body if isinstance(n, ast.ClassDef) and n.name == name)
            cls.body = [n for n in cls.body if (
                isinstance(n, ast.Assign) and n.targets[0].id in
                {"CATEGORY", "RETURN_TYPES", "RETURN_NAMES", "OUTPUT_NODE", "TITLE"}
            ) or getattr(n, "name", "") in ("INPUT_TYPES", "get_filename_list")]
            if not any(getattr(n, "name", "") == "INPUT_TYPES" for n in cls.body):
                raise ValueError(name)
            pieces.append(ast.unparse(cls) + '\n    FUNCTION = "disabled"\n    disabled = disabled')
            all_names.append(name)
    pieces.append("NODE_CLASS_MAPPINGS = {" + ", ".join(repr(n) + ": " + n for n in all_names) + "}")
    DEST.mkdir(exist_ok=True)
    (DEST / "__init__.py").write_text("\n\n".join(pieces) + "\n", "utf8")
    print(f"h3_staged={len(all_names)} inference=disabled")


if __name__ == "__main__":
    stage()


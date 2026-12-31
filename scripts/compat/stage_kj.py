"""从固定 KJNodes 版本提取多输入与缩放测试所需的原始定义。
只写 target 下独立的测试副本。没有加载用户插件或执行上游安装脚本。
"""
import ast
import hashlib
from pathlib import Path
import urllib.request
from zipfile import ZipFile

ROOT = Path(__file__).resolve().parents[2] / "target"
DEST = ROOT / "comfy-test/custom_nodes/better_kj_fixture"
REV = "57105374f47d0fbb49c9c3926fb981702e0a4b5c"
SHA = "b6c7f23bfe0a16b332956a71cc5b04be1b5b6fca8559ff07b83448411cc8a82a"
EXTRACT = {
    "utility/utility.py": "string_to_color",
    "nodes/nodes.py": "JoinStrings JoinStringMulti ConditioningMultiCombine",
    "nodes/mask_nodes.py": "MaskBatchMulti",
    "nodes/image_nodes.py": (
        "ImageBatchMulti ImageAddMulti ImageConcanate ImageConcatMulti ImageResizeKJv2 ImagePadKJ "
        "CrossFadeImagesMulti TransitionImagesMulti transition_images gaussian_blur crossfade "
        "ease_in ease_out ease_in_out bounce elastic glitchy exponential_ease_out easing_functions"
    ),
}
PUBLIC = """JoinStrings JoinStringMulti ImageResizeKJv2 ImageBatchMulti ImageAddMulti
ImageConcatMulti CrossFadeImagesMulti TransitionImagesMulti MaskBatchMulti ConditioningMultiCombine""".split()
IMPORTS = """from typing import List
import logging, math, torch
import torch.nn.functional as F
from PIL import ImageColor
from comfy import model_management
from comfy.utils import common_upscale, ProgressBar
from comfy_api.latest import io
from server import PromptServer
from nodes import MAX_RESOLUTION
WEB_DIRECTORY = "./web"
"""


def stage():
    if not (ROOT / "comfy-test/main.py").is_file() or not DEST.resolve().is_relative_to(ROOT):
        raise SystemExit("需要在 target/comfy-test 准备独立服务")
    archive = ROOT / "kj-pinned.zip"
    if not archive.exists():
        url = f"https://codeload.github.com/kijai/ComfyUI-KJNodes/zip/{REV}"
        with urllib.request.urlopen(url, timeout=60) as response:
            data = response.read()
        if hashlib.sha256(data).hexdigest() != SHA:
            raise ValueError("KJNodes 下载校验失败")
        archive.write_bytes(data)
    if hashlib.sha256(archive.read_bytes()).hexdigest() != SHA:
        raise ValueError("KJNodes 存档校验失败")
    prefix = f"ComfyUI-KJNodes-{REV}/"
    code = [IMPORTS]
    with ZipFile(archive) as src:
        for path, names in EXTRACT.items():
            wanted = set(names.split())
            for n in ast.parse(src.read(prefix + path)).body:
                name = getattr(n, "name", None)
                if isinstance(n, ast.Assign) and len(n.targets) == 1:
                    name = getattr(n.targets[0], "id", None)
                if name in wanted:
                    code.append(ast.unparse(n))
                    wanted.remove(name)
            if wanted:
                raise ValueError(wanted)
        # 保持上游展示名称，避免独立构建的执行图只因 _meta 标题不同而出现差异。
        config = next(n.value for n in ast.parse(src.read(prefix + "__init__.py")).body
                      if isinstance(n, ast.Assign) and getattr(n.targets[0], "id", None) == "NODE_CONFIG")
        labels = {k.value: next(v.value for f, v in zip(entry.keys, entry.values) if f.value == "name")
                  for k, entry in zip(config.keys, config.values) if k and k.value in PUBLIC}
        if set(labels) != set(PUBLIC):
            raise ValueError("上游类名映射发生了变化")
        code.append("NODE_DISPLAY_NAME_MAPPINGS = " + repr(labels))
        code.append("NODE_CLASS_MAPPINGS = {k: globals()[k] for k in NODE_DISPLAY_NAME_MAPPINGS}")
        # 保留原版 setupDynamicInputs 和对应 switch 分支用于浏览器对照。
        # 校验包摘要后按固定边界截取，不加载其余插件、音频或硬件初始化。
        js = src.read(prefix + "web/js/jsnodes.js").decode()
        js = (js[:js.index('case "FluxBlockLoraSelect"')] +
              js[js.index('case "JoinStringMulti"'):js.index('case "SoundReactive"')] +
              "}}});\n")
    (DEST / "web").mkdir(parents=True, exist_ok=True)
    (DEST / "web/multi.js").write_text(js, "utf8")
    (DEST / "__init__.py").write_text("\n\n".join(code), "utf8")
    print("Staged", len(PUBLIC), "KJNodes classes")


if __name__ == "__main__":
    stage()

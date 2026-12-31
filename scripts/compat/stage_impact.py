"""为隔离服务提取固定版本的开关、遮罩和提示词逻辑。只在 target 内生成文件。
使用上游 UI 脚本核对端口变更与保存，附加模型节点只注册元数据。
"""
import ast
from hashlib import sha256
from io import BytesIO
from pathlib import Path
from urllib.request import urlopen
from zipfile import ZipFile

ROOT = Path(__file__).resolve().parents[2] / "target"
DEST = ROOT / "comfy-test/custom_nodes/better_impact_fixture"


def checked(name, url, digest):
    cache = ROOT / ("im-" + name)
    if cache.is_file():
        data = cache.read_bytes()
    else:
        with urlopen(url, timeout=45) as r:
            data = r.read(8 << 20)
    if sha256(data).hexdigest() != digest:
        raise ValueError(name)
    return data


def pick(data, keys, schema=False):
    """保留指定顶层定义。模型下载、文件读取、插件注册及其他模块初始化全部跳过。"""
    wanted = set(keys.split())
    out = []
    for n in ast.parse(data.decode("utf-8-sig")).body:
        key = getattr(n, "name", None)
        if isinstance(n, ast.Assign):
            key = ast.unparse(n.targets[0])
        if key not in wanted:
            continue
        if schema:
            fn = next(a.value.value for a in n.body
                      if isinstance(a, ast.Assign) and ast.unparse(a.targets[0]) == "FUNCTION")
            n.body = [a for a in n.body if isinstance(a, ast.Assign) or getattr(a, "name", "") == "INPUT_TYPES"]
            n.body += ast.parse(f'def {fn}(self, **kwargs): raise RuntimeError("schema only")').body
        out.append(ast.unparse(n))
        wanted.remove(key)
    if wanted:
        raise ValueError(wanted)
    return "\n\n".join(out)


def main():
    if not DEST.parent.is_dir() or DEST.resolve() != DEST:
        raise ValueError("需要隔离服务")
    pack = ZipFile(BytesIO(checked(
        "pack.zip", "https://cdn.comfy.org/drltdata/comfyui-impact-pack/8.28.2/node.zip",
        "f907b19880b3847d3ada2f86949cc5b4bc72f9e7b0ba5fea8beaa6dad718d28e")))
    wl = ZipFile(BytesIO(checked(
        "wl.zip", "https://cdn.comfy.org/weilin/weilin-comfyui-tools/0.0.72/node.zip",
        "c7a75cdafcdbe02f50e6c084f1f04f17ec0467a6f30272eb592b391c53643e17")))
    sub = checked("sub.py", "https://raw.githubusercontent.com/ltdrdata/ComfyUI-Impact-Subpack/"
                  "b4bf952cde06df01eb3deff27d6dc6a9fc9d464a/modules/subpack_nodes.py",
                  "11b5c31261325308d63b8b9beb2e917042b36c16ba9716443675aa9fa5a591e8")

    def src(name):
        return pack.read("modules/impact/" + name + ".py")

    pieces = ["""import inspect, json, logging, sys, torch, cv2, nodes, comfy.samplers
import numpy as np
from collections import namedtuple
from nodes import MAX_RESOLUTION
from types import SimpleNamespace

# 独立服务无检测器模型。保留上游对目录为空时的处理，不伪造可执行的权重。
folder_paths = SimpleNamespace(get_filename_list=lambda name: [])
placeholder_text = "input prompt words"
node_name_text = "WeiLin Node Tools"
def go_run_node_auto_random_tag(*args):
    raise RuntimeError("template service disabled")
""",
        pick(src("utils"), "AnyType any_typ make_2d_mask make_3d_mask make_crop_region normalize_region"),
        pick(src("core"), "SEG is_execution_model_version_supported ADDITIONAL_SCHEDULERS get_schedulers "
                          "mask_to_segs segs_to_combined_mask"),
        "utils = core = sys.modules[__name__]",
        pick(src("util_nodes"), "GeneralSwitch"),
        pick(src("segs_nodes"), "MaskToSEGS SegsToCombinedMask"),
        pick(src("detectors"), "SAM_MODEL_TOOLTIP SAM_MODEL_TOOLTIP_OPTIONAL DILATION_TOOLTIP "
                               "DETECTION_HINT_TOOLTIP BBOX_EXPANSION_TOOLTIP MASK_HINT_THRESHOLD_TOOLTIP "
                               "MASK_HINT_USE_NEGATIVE_TOOLTIP"),
        pick(src("detectors"), "SAMDetectorCombined SimpleDetectorForEach", True),
        pick(src("impact_pack"), "SAMLoader DetailerForEachAutoRetry", True),
        pick(sub, "UltralyticsDetectorProvider", True),
        pick(wl.read("__init__.py"), "AnyType ANY is_json WeiLinPromptUIWithoutLora"),
        """NODE_CLASS_MAPPINGS = {cls.__name__: cls for cls in (
    MaskToSEGS, SegsToCombinedMask, SAMDetectorCombined, SAMLoader, DetailerForEachAutoRetry,
    UltralyticsDetectorProvider, WeiLinPromptUIWithoutLora)}
NODE_CLASS_MAPPINGS.update(ImpactSwitch=GeneralSwitch, ImpactSimpleDetectorSEGS=SimpleDetectorForEach)
NODE_DISPLAY_NAME_MAPPINGS = {"ImpactSwitch": "Switch (Any)", "WeiLinPromptUIWithoutLora": "WeiLin Prompt Editor",
                              "MaskToSEGS": "MASK to SEGS", "SegsToCombinedMask": "SEGS to MASK (combined)"}
WEB_DIRECTORY = "./js"
"""]
    code = "\n\n".join(pieces)
    compile(code, "fixture", "exec")
    (DEST / "js").mkdir(parents=True, exist_ok=True)
    for name, data in [("js/impact-pack.js", pack.read("js/impact-pack.js")),
                       ("js/common.js", pack.read("js/common.js")),
                       ("js/weilin.js", wl.read("js_node/weilin_prompt_ui_node.js")),
                       ("__init__.py", code.encode())]:
        path = DEST / name
        if path.resolve() != path:
            raise ValueError("unexpected path")
        path.write_bytes(data)


if __name__ == "__main__":
    main()

"""只处理项目 target 中的固定插件版本，不读取任何用户服务配置或模型。
保留 Prompt Assistant 的 v3 声明和执行方法，替换推理边界为本地记录器。
PixAI 只替换权重装载，仍运行原始张量预处理、阈值判断、过滤和排序代码。
"""
import ast
from hashlib import sha256
from pathlib import Path
from urllib.request import urlopen
from zipfile import ZipFile

from expand_schema import ROOT, REV, SHA

TAG = "2805e3f33e6e9fb7262e75374df46187a246ba1c"
TAG_SHA = "941db2e9e2042471d39580b2aee7b4217a03545a204f22f800b16e6dcc79c36e"
LEGACY = "0094e546d6c90022fb3247bc679b683cdd134581"
LEGACY_SHA = "0ffe7f3270cc3abbfbcfb4379f6b44770fe411b9e1014f1ed2c74a15b4c1ee8c"


def archive(name, repo, version, digest):
    local = ROOT / name
    if not local.exists():
        with urlopen(f"https://codeload.github.com/{repo}/zip/{version}", timeout=50) as response:
            data = response.read(4 << 20)
        if sha256(data).hexdigest() != digest:
            raise ValueError(name)
        local.write_bytes(data)
    if sha256(local.read_bytes()).hexdigest() != digest:
        raise ValueError(name)
    return ZipFile(local)


def tree(z, name):
    return ast.parse(z.read(z.namelist()[0] + name + ".py"))


def find(module, name):
    item, = (node for node in module.body if getattr(node, "name", None) == name)
    return item


class LocalConfig(ast.NodeTransformer):
    """配置对象由测试模块提供，禁止加载外部插件的初始化逻辑。"""
    def visit_ImportFrom(self, node):
        if node.module != "config_manager":
            raise ValueError(node.module)
        return None


def assistant(z, name, base, kind):
    cls = find(tree(z, "node/" + name), base)
    mixin = next(c for c in tree(z, f"node/base/{kind}_node_base").body if isinstance(c, ast.ClassDef))
    common = next(c for c in tree(z, "node/base/base_node").body if isinstance(c, ast.ClassDef))
    # 将需要的基类方法并入原类，ComfyUI 在执行时会创建节点副本。
    cls.bases = [ast.Name(id="Recorder"), cls.bases[-1]]
    cls.body += [find(common, "_service_requires_api_key"), find(mixin, "parse_service_model"),
                 find(mixin, "get_" + kind + "_service_options")]
    if kind == "vlm":
        cls.body += [find(mixin, "_image_to_base64"), find(mixin, "_compute_image_hash")]
    return ast.unparse(LocalConfig().visit(cls))


def main():
    dest = ROOT / "comfy-test/custom_nodes/better_assist_fixture"
    if not dest.parent.is_dir() or not dest.resolve().is_relative_to(ROOT):
        raise ValueError("需要项目内独立的测试服务")
    body = [Path(__file__).with_name("assist_fixture.py.in").read_text("utf8")]
    with archive("pa-pinned.zip", "yawiii/ComfyUI-Prompt-Assistant", REV, SHA) as pa:
        image = tree(pa, "utils/image")
        body.extend(ast.unparse(find(image, name)) for name in ("tensor_to_base64", "compute_image_hash"))
        body.append(assistant(pa, "expand_node", "PromptExpand", "llm"))
        body.append(assistant(pa, "image_caption_node", "ImageCaptionNode", "vlm"))
    with archive("tagger-" + TAG[:8] + ".zip", "sln77/ComfyUI-Tagger", TAG, TAG_SHA) as tags:
        src = tree(tags, "pixai_tagger")
        tagger = find(src, "PixAITagger")
        tagger.body.remove(find(tagger, "load_resources"))
        tagger.bases = [ast.Name(id="SyntheticWeights")]
        body.extend([ast.unparse(find(src, "rescale_pad")), ast.unparse(tagger),
                     ast.unparse(find(tree(tags, "tag_combiner"), "TagCombiner"))])
    with archive("tagger-" + LEGACY[:8] + ".zip", "sln77/ComfyUI-Tagger", LEGACY, LEGACY_SHA) as old:
        legacy = find(tree(old, "pixai_tagger"), "PixAITagger")
        if ast.dump(find(tagger, "INPUT_TYPES")) != ast.dump(find(legacy, "INPUT_TYPES")):
            raise ValueError("两个 PixAI 版本的控件不同")
        combiner = find(tree(old, "tag_combiner"), "TagCombiner")
        combiner.name = "LegacyCombiner"
        body.append(ast.unparse(combiner))
    body.append('''NODE_CLASS_MAPPINGS = {
    "PromptExpand": PromptExpand, "ImageCaptionNode": ImageCaptionNode,
    "PixAITagger": PixAITagger, "TagCombiner": TagCombiner, "BCUI_LegacyTags": LegacyCombiner,
}''')
    data = "\n\n".join(body)
    compile(data, "<fixture>", "exec")
    dest.mkdir(exist_ok=True)
    (dest / "__init__.py").write_text(data, "utf8")


if __name__ == "__main__":
    main()

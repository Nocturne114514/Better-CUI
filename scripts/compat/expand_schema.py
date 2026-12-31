"""只生成 PromptExpand 离线预检目录，不向后端注册或执行节点。
读取固定版本的 define_schema，服务名与规则选择使用空配置，不读取用户环境。
"""
import ast
import hashlib
import json
from pathlib import Path
import sys
import urllib.request
from zipfile import ZipFile

ROOT = Path(__file__).resolve().parents[2] / "target"
REV = "e0587e6d50939ae05e92922f1ed2fce008c7f622"
SHA = "1619ed86fdd47147c2374e98acf278f3600458c051340a4af6a7a0db4d4f97a1"


def schema_method():
    archive = ROOT / "pa-pinned.zip"
    if not archive.exists():
        url = f"https://codeload.github.com/yawiii/ComfyUI-Prompt-Assistant/zip/{REV}"
        with urllib.request.urlopen(url, timeout=60) as response:
            data = response.read()
        if hashlib.sha256(data).hexdigest() != SHA:
            raise ValueError("下载内容不符")
        archive.write_bytes(data)
    if hashlib.sha256(archive.read_bytes()).hexdigest() != SHA:
        raise ValueError("Prompt Assistant 版本校验失败")
    with ZipFile(archive) as src:
        tree = ast.parse(src.read(f"ComfyUI-Prompt-Assistant-{REV}/node/expand_node.py"))
    cls, = [c for c in tree.body if isinstance(c, ast.ClassDef) and c.name == "PromptExpand"]
    method, = [m for m in cls.body if isinstance(m, ast.FunctionDef) and m.name == "define_schema"]
    # 仅替换方法内配置对象的来源。控件、标志、连接端口及顺序由固定版本声明。
    imports = [stmt for stmt in method.body if isinstance(stmt, ast.ImportFrom)]
    if len(imports) != 1 or imports[0].module != "config_manager":
        raise ValueError("配置接口变更")
    method.body.remove(imports[0])
    return method


def build():
    method = schema_method()
    sys.path.insert(0, str(ROOT / "comfy-test"))
    from comfy_api.latest import io

    class NoConfig:
        @staticmethod
        def get_system_prompts():
            return {}

    namespace = dict(io=io, config_manager=NoConfig)
    # 在已固定摘要的源码中只编译单个方法，绝不导入服务初始化、网络客户端和执行逻辑。
    exec(compile(ast.Module(body=[method], type_ignores=[]), "<schema>", "exec"), namespace)
    class SchemaOnly(io.ComfyNode):
        define_schema = namespace["define_schema"]

        @classmethod
        def get_llm_service_options(cls):
            return []

        @classmethod
        def execute(cls, **kwargs):
            raise RuntimeError("仅供离线目录比较")

    catalog = json.loads((ROOT / "kj-catalog.json").read_bytes())
    if "PromptExpand" in catalog:
        raise ValueError("请使用不含 PromptExpand 的隔离测试目录")
    info = SchemaOnly.GET_NODE_INFO_V1()
    catalog["PromptExpand"] = info
    (ROOT / "expand-check.json").write_text(json.dumps(catalog, ensure_ascii=False), "utf8")
    print("schema_only=PromptExpand", "required", list(info["input"]["required"]),
          "optional", list(info["input"]["optional"]))


if __name__ == "__main__":
    build()

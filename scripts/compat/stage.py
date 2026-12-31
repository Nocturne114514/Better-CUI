"""只在项目 target 下准备隔离后端的插件子集，不接触用户安装的插件与模型。
固定源码版本和内容，提取已核对的类与函数体，跳过索引器、模型下载和 Web 插件。
"""
import ast
import hashlib
import urllib.request
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2] / "target"
DEST = ROOT / "comfy-test/custom_nodes/better_cui_fixture"
LM = "willmiao/ComfyUI-Lora-Manager/6d3f82976fd140499bcb000a3c078dbd31d98898/py/nodes/"
# 复用插件的触发词、相对路径匹配和推荐权重入口，磁盘索引使用隔离的合成记录。
SOURCES = [
    (LM.replace("/nodes/", "/routes/")+"lora_routes.py", "0F789E50C60DAE907FB21F114ACB653919B445724F097FC9FA96086758B3378A", "LoraRoutes.get_lora_trigger_words get_lora_usage_tips_by_path"),
    (LM.replace("/nodes/", "/services/")+"lora_service.py", "5658F5586BDE41E2CCD2890BB347809C39346DA22081D5DB9E4CA5B9979C5DF3", "LoraService.get_lora_trigger_words get_lora_usage_tips_by_relative_path"),
    (LM.replace("/nodes/", "/routes/handlers/")+"model_handlers.py", "1B716F2B3286B1AAF421000AA801A66EF865CBD2D2E5F5419B5C5283DD248BDB",
     "ModelQueryHandler.get_relative_paths"),
    (LM.replace("/nodes/", "/services/")+"base_model_service.py", "7BC1ABE37141C5768956CDED889C88288495BB1665C7EE94556F98CD1B13E001",
     "BaseModelService._parse_search_tokens _remove_model_extension _relative_path_matches_tokens _relative_path_sort_key _relative_path_folder_group_sort_key search_relative_paths"),
    ("MeeeyoAI/ComfyUI_StringOps/d683188ef829c14be8f1a05385345583bd82ee50/meyo_node_String.py",
     "BBEFEEF67D795BA435765F9204B7F1DB8A8D901F03476246042F7382BB5BEEAB", "TextToList"),
    ("Suzie1/ComfyUI_Comfyroll_CustomNodes/d78b780ae43fcf8c6b7c6505e6ffb4584281ceca/nodes/nodes_utils_logic.py",
     "716F6BE18265C0AB14F473BB21515D20787B8619375CE1FB82A132CB3673AF6E", "CR_TextInputSwitch"),
    ("yolain/ComfyUI-Easy-Use/f552f400d00bd4d5f9b87fde72ec5759a7626a10/py/nodes/prompt.py",
     "C0B87B7FCC6CC7A9A5D456807B8E7575FCF5A7871B1956855D77E9E448DB32AA", "promptList"),
    ("pythongosssss/ComfyUI-Custom-Scripts/609f3afaa74b2f88ef9ce8d939626065e3247469/py/show_text.py",
     "FB4182F541CAED98621FD30CF4AD87D7A7DEB2680CFAFBCFBEB769355570CC8E", "ShowText"),
    (LM+"utils.py", "FEB25FFE1DB896193AE092931F5270ECF3D2BC09720E7C4837E629D603F1D22E",
     "AnyType FlexibleOptionalInputType get_loras_list extract_lora_name get_lora_syntax_format apply_lora_syntax_format validate_lora_entries detect_nunchaku_model_kind"),
    (LM+"trigger_word_toggle.py", "2A208AEB321CF703FE6AC0F9F1C7DB24B4B963FB452C30E44EECAB4BE144448C", "TriggerWordToggleLM"),
    (LM+"lora_stacker.py", "DD74236ECEB39ADE188CFEBD33ECCB8CD78D01709CFBFE457C76F950EF91F565", "LoraStackerLM"),
    (LM+"lora_stack_combiner.py", "FA466664479588507316963D0F07F49DCF6CED4C9022C05108FF8D37F92CA622",
     "_STACK_INPUT_PATTERN _is_stack_input _stack_slot_number _LoraStackOptionalInputs LoraStackCombinerLM"),
    (LM+"lora_loader.py", "84675C82C9C3FE0F663D99DBBEC810C324B657BC9F179C5C66E39F799C30D847",
     "_collect_stack_entries _collect_widget_entries _format_loaded_loras _apply_entries LoraLoaderLM"),
]


def definitions(path, digest, names):
    """只提取目标定义，缺项或上游变更时拒绝生成。"""
    src = ROOT / "reference" / Path(path).name
    if not src.exists():
        src.parent.mkdir(parents=True, exist_ok=True)
        with urllib.request.urlopen("https://raw.githubusercontent.com/" + path, timeout=30) as response:
            data = response.read()
    else:
        data = src.read_bytes()
    if hashlib.sha256(data).hexdigest().upper() != digest:
        raise ValueError(f"源码校验失败 {path}")
    if not src.exists():
        src.write_bytes(data)
    tree = ast.parse(data)
    nodes = {n.name: n for n in tree.body if isinstance(n, (ast.FunctionDef, ast.ClassDef))}
    # 合并器的旧 a/b 端口和数字端口共用上游正则，不复制一份测试实现。
    for item in tree.body:
        if isinstance(item, ast.Assign) and len(item.targets) == 1 and isinstance(item.targets[0], ast.Name):
            nodes[item.targets[0].id] = item
    if "." in names:
        # 同一个容器类的静态匹配函数与异步入口一起提取，保留装饰器。
        cls, methods = names.split(".", 1)
        selected = []
        for method in methods.split():
            found, = [n for n in nodes[cls].body
                      if isinstance(n, (ast.FunctionDef, ast.AsyncFunctionDef)) and n.name == method]
            selected.append(found)
        return ast.unparse(ast.ClassDef(name=cls, bases=[], keywords=[], body=selected, decorator_list=[], type_params=[]))
    return "\n\n".join(ast.unparse(nodes[name]) for name in names.split())


if __name__ == "__main__":
    if not (ROOT / "comfy-test/main.py").is_file() or not DEST.resolve().is_relative_to(ROOT):
        raise SystemExit("需要 target/comfy-test 中独立的 ComfyUI 测试副本")
    bodies = [definitions(*item) for item in SOURCES]
    # 仅在离线浏览器对照中接入这些回调，不注册到用户的服务。
    for name, digest in [
        ("autocomplete.js", "5792DAB71EAD1663256380AC38A39B5E41E1AA98F503A0826C9C9B7E04777951"),
        ("utils.js", "A2D18B659969CE7171861380BAAB007DBCA3C9CF2EA68FC550E787D28A4F8F5D"),
        ("lora_stack_dynamic_inputs.js", "9798F74A75CB653A07E1DCDFFDD34CA6B42D1165D7C879DF09AA01EFF485EE30"),
        ("loras_widget_events.js","7CAB08309796E9E5DD48599084BF3AAEFE52226E4D6B16D2710DD74E63D1DAFE"),
        ("loras_widget.js", "3CB101AAC5F882512E463D4214E457ACDCDBED7C0F9FA0D32B6D17BCDAA06C44"),
        ("loras_widget_utils.js", "541F4FCAF687B2342FA09B1A3689F1D03254F6DCA73A518918C8DB4279518103"),
        ("tags_widget.js", "03ACA80F0A035F60A42083DCF063AF7BBCC4336E3F3F35B15526B880811446B7"),
        ("trigger_word_toggle.js", "B1246CD349C20409FFFF368F5C09E842950C59088346F9E7C2BEE4B835E51429"),
    ]:
        js = ROOT / "reference" / name
        if js.exists():
            data = js.read_bytes()
        else:
            url = "https://raw.githubusercontent.com/" + LM.split("py/nodes/")[0] + "web/comfyui/" + name
            with urllib.request.urlopen(url, timeout=30) as response:
                data = response.read()
        if hashlib.sha256(data).hexdigest().upper() != digest:
            raise ValueError(f"{name} 脚本摘要不匹配")
        if not js.exists():
            js.write_bytes(data)
    template = Path(__file__).with_name("fixture.py.in").read_text("utf-8")
    DEST.mkdir(exist_ok=True)
    (DEST / "__init__.py").write_text(template.replace("# UPSTREAM", "\n\n".join(bodies)), "utf-8")
    print("Staged eight upstream node classes for the isolated CPU service")


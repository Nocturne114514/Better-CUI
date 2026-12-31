"""用固定图库声明和合成扩展声明验证 Rust 命令行恢复。
仅读本机测试服务的单节点元数据。创建、检查和渲染操作均使用离线目录，
不会提交任务、访问图库站点或加载本机工作流。
"""
import argparse
import copy
import json
import subprocess
import tempfile
from pathlib import Path
from urllib.request import urlopen

ROOT = Path(__file__).resolve().parents[2]
CLASS = "DanbooruGalleryNode"
SAMPLE = ROOT / "examples/api/board-random.json"


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--exe", type=Path, default=ROOT / "target/release/Better-CUI.exe")
    parser.add_argument("--probe", action="store_true", help="使用 metrics 构建测量 API 预览窗口")
    args = parser.parse_args()
    exe = args.exe.resolve(strict=True)
    with urlopen(f"http://127.0.0.1:18189/object_info/{CLASS}", timeout=10) as response:
        fixed = json.load(response)
    assert fixed[CLASS]["python_module"] == "custom_nodes.better_board_fixture"
    # 只改变三个控件声明，不实现或假冒图库后端。API 中不含种子推进策略。
    extended = copy.deepcopy(fixed)
    node = extended[CLASS]
    node["input"]["required"] = {
        "random_mode": ["BOOLEAN", {"default": False}],
        "random_count": ["INT", {"default": 1}],
        "seed": ["INT", {"default": 0, "control_after_generate": True}],
    }
    node["input_order"]["required"] = list(node["input"]["required"])
    source = json.loads(SAMPLE.read_text("utf8"))["1"]["inputs"]
    with tempfile.TemporaryDirectory(dir=ROOT / "target") as directory:
        temp = Path(directory)
        catalogs = {"fixed": temp / "fixed.json", "extended": temp / "extended.json"}
        for name, value in (("fixed", fixed), ("extended", extended)):
            catalogs[name].write_text(json.dumps(value), "utf8")

        def run(path, kind, *options, reject=False):
            result = subprocess.run(
                [exe, path, "--catalog", catalogs[kind], *options], cwd=ROOT,
                capture_output=True, encoding="utf8", timeout=60,
            )
            if reject:
                assert result.returncode and "仅支持固定列表" in result.stderr, result.stderr
            else:
                result.check_returncode()
            return result.stdout

        for name in catalogs:
            output = temp / f"{name}-canvas.json"
            run(SAMPLE, name, "--import-api", output)
            n = json.loads(output.read_text("utf8"))["nodes"][0]
            assert [p["name"] for p in n["inputs"]] == [
                "bypass_image", "bypass_prompts", "random_mode", "random_count", "seed"
            ]
            assert len(n["widgets_values"]) == 11
            assert n["widgets_values_named"] == {**source, "control_after_generate": "fixed"}
            run(output, "fixed", "--check", reject=True)
            api = temp / f"{name}-round.json"
            run(output, "extended", "--export-api", api)
            assert json.loads(api.read_text("utf8"))["1"]["inputs"] == source
            # 检查直接打开 API 和保存成画布再打开的视口。标题与提示栏因
            # 路径不同，分开输出，不把整窗 PNG 当成内容相等的证明。
            for src in (SAMPLE, output):
                path = temp / f"{name}-{src.stem}.png"
                run(src, name, "--inspect", "1", "--render", path)
                assert path.read_bytes().startswith(b"\x89PNG\r\n\x1a\n")
            print(f"catalog={name} restored=11 ports=5 fixed_rejected=1 inputs_identical=1 renders=2")
        if args.probe:
            print(run(SAMPLE, "fixed", "--inspect", "1", "--probe", "--hidden").strip())
            print(run(SAMPLE, "extended", "--api-preview", "--probe", "--hidden").strip())
        print("simulated_extended_schema=true submitted=0")


if __name__ == "__main__":
    main()

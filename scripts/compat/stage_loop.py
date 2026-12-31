"""为隔离服务准备固定版本的 MiniMax H3 Loop 插件和测试专用的可预测解码器。
不下载安装模型。测试节点只接受内存中的输入，不加载用户文件。
"""
from hashlib import sha256
from pathlib import Path
from urllib.request import urlopen

ROOT = Path(__file__).resolve().parents[2] / "target"
DEST = ROOT / "comfy-test/custom_nodes/better_loop_fixture"
REV = "e18b1de3d41f5dd8f4ad5fcdc50a72264d2746e6"
DIGEST = "f78010383d909a6f2691bfb524d42d55de5f4dd27af35087959e0fc636b96f30"


def main():
    if not DEST.parent.is_dir() or DEST.resolve() != DEST:
        raise RuntimeError("需要项目的隔离测试环境")
    local = ROOT / "mt-loop-__init__.py"
    if local.exists():
        src = local.read_bytes()
    else:
        with urlopen(f"https://raw.githubusercontent.com/pxl-pshr/ComfyUI-MiniMaxH3-Loop/{REV}/__init__.py",
                     timeout=30) as r:
            src = r.read(1 << 20)
    if sha256(src).hexdigest() != DIGEST:
        raise ValueError("Loop 插件校验失败")
    DEST.mkdir(exist_ok=True)
    adapter = Path(__file__).with_name("loop_fixture.py").read_bytes()
    for name, data in [("__init__.py", src + b"\n\nfrom .loop_fixture import Probe, Refs, Trace\n"
                        b'NODE_CLASS_MAPPINGS.update(BCUI_LoopProbe=Probe, BCUI_LoopRefs=Refs, BCUI_LoopTrace=Trace)\n'),
                       ("loop_fixture.py", adapter)]:
        path = DEST / name
        if path.resolve() != path:
            raise ValueError("unexpected fixture path")
        compile(data, name, "exec")
        path.write_bytes(data)


if __name__ == "__main__":
    main()

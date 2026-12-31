"""只在隔离服务中安装工作流所用版本的 DaSiWa 开关，不载入同包的模型和其它插件。"""
from hashlib import sha256
from pathlib import Path
from urllib.request import urlopen

ROOT = Path(__file__).resolve().parents[2]
BASE = "https://raw.githubusercontent.com/darksidewalker/ComfyUI-DaSiWa-Nodes/25eb3ed87d4730229dbd707678d662269e78f410/"
FILES = {
    "nodes/nodes_status_switch.py": "0b528f0759f4dd031579415e9f539613b74a0c82db5acaecb9c93362ca2162c4",
    "js/node_status_switch.js": "1af30206afb1773236fcc8a0bffe040892a147e306d6d45c3dace1f2d48f129d",
}


def main():
    folder = ROOT / "target/comfy-test/custom_nodes/better_switch_fixture"
    if not folder.parent.is_dir():
        raise RuntimeError("请先准备隔离后端")
    for src, digest in FILES.items():
        cache = ROOT / "target" / Path(src).name
        if cache.is_file():
            data = cache.read_bytes()
        else:
            with urlopen(BASE + src, timeout=30) as response:
                data = response.read()
        if sha256(data).hexdigest() != digest:
            raise ValueError(src)
        path = folder / src.removeprefix("nodes/")
        path.parent.mkdir(parents=True, exist_ok=True)
        path.write_bytes(data)
    (folder / "__init__.py").write_text(
        'from .nodes_status_switch import DaSiWa_NodeStatusSwitch\n'
        'NODE_CLASS_MAPPINGS={"DaSiWa_NodeStatusSwitch":DaSiWa_NodeStatusSwitch}\n'
        'WEB_DIRECTORY="./js"\n', "utf8")


if __name__ == "__main__":
    main()

"""只安装固定版本的 MOSS 合并节点。服务位于 target，不访问用户模型目录。"""
from hashlib import sha256
from pathlib import Path
from urllib.request import urlopen

ROOT = Path(__file__).resolve().parents[2]
BASE = "https://raw.githubusercontent.com/slmonker/ComfyUI-MOSS-Merge-Presets/adaa27eeb827a722573bfc44b259db231d5b5cd2/"
FILES = {
    "__init__.py": "6ED51CAAE725DF8F568E1F3966E5AB5F3C9AC50512F1E7214C6B21D5AECE4506",
    "web/moss_merge_presets.js": "56ABA9180C2406223D812DD64FAF002233E873EA26D5D162EC94790843C8840A",
    "LICENSE": "18FB3226D3E48CC63C3CAA8B2820B0EF3F39A59B0880FA00FE61FD81DE2CC758",
}


def main():
    folder = ROOT / "target/comfy-test/custom_nodes/better_moss_fixture"
    if not folder.parent.is_dir() or not folder.resolve().is_relative_to(ROOT / "target"):
        raise RuntimeError("需要项目内的隔离服务")
    for src, digest in FILES.items():
        cache = ROOT / "target" / ("moss-ref-" + Path(src).name)
        if cache.is_file():
            data = cache.read_bytes()
        else:
            with urlopen(BASE + src, timeout=30) as response:
                data = response.read()
        if sha256(data).hexdigest().upper() != digest:
            raise ValueError(src)
        path = folder / src
        path.parent.mkdir(parents=True, exist_ok=True)
        if src == "__init__.py":
            data += b"\n" + Path(__file__).with_name("moss_fixture.py.in").read_bytes()
        path.write_bytes(data)


if __name__ == "__main__":
    main()

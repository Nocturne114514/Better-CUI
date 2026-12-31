"""在 target 的隔离 ComfyUI 测试副本中安装工作流记录的 VHS 版本。
仅解包校验过的固定版本，不改动日常服务和真实输入、模型或输出目录。
"""
from pathlib import Path
from urllib.request import urlopen
from zipfile import ZipFile
from hashlib import sha256

REV = "4ee72c065db22c9d96c2427954dc69e7b908444b"
SHA = "34a0bdd4e35ddadd84db7fcbf58daf6c3ebbab720bff6cdb50621571279c5765"
ROOT = Path(__file__).resolve().parents[2] / 'target'
DEST = ROOT / 'comfy-test/custom_nodes/ComfyUI-VideoHelperSuite'


def main():
    archive = ROOT / f"vhs-{REV}.zip"
    if not DEST.parent.is_dir():
        raise RuntimeError("请先准备 target/comfy-test 测试副本")
    if not archive.is_file():
        with urlopen(f"https://codeload.github.com/Kosinkadink/ComfyUI-VideoHelperSuite/zip/{REV}", timeout=60) as src:
            data = src.read()
        if sha256(data).hexdigest() != SHA:
            raise RuntimeError("插件归档校验失败")
        archive.write_bytes(data)
    if sha256(archive.read_bytes()).hexdigest() != SHA:
        raise RuntimeError("本地插件归档校验失败")
    with ZipFile(archive) as z:
        for info in z.infolist():
            if info.is_dir():
                continue
            rel = Path(info.filename).relative_to(f"ComfyUI-VideoHelperSuite-{REV}")
            dst = DEST / rel
            if not dst.resolve().is_relative_to(DEST.resolve()):
                raise RuntimeError("非法路径")
            data = z.read(info)
            if dst.exists():
                if dst.read_bytes() != data:
                    raise RuntimeError(f"测试副本含本地修改，未覆盖 {rel}")
                continue
            dst.parent.mkdir(parents=True, exist_ok=True)
            dst.write_bytes(data)
    print("VHS staged", REV)


if __name__ == "__main__":
    main()

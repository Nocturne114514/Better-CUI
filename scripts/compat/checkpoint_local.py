"""仅用于 Windows 本地 SDXL 回归。将一个 safetensors 顺序读到独立临时目录，
对照完成或抛出异常时退出专用进程并移除副本。不修改模型源文件和常用后端。
"""
import argparse
import hashlib
import json
import math
import os
import shutil
import socket
import subprocess
import sys
import tempfile
import time
from contextlib import contextmanager
from pathlib import Path
from urllib.error import URLError
from urllib.request import urlopen

ROOT = Path(__file__).resolve().parents[2]
TARGET = ROOT / "target"
VENV = TARGET / "test-venv"
SERVER = TARGET / "comfy-test"
ALIAS = "isolated-sdxl.safetensors"
MODULES = ("better_gpu_fixture", "better_checkpoint_fixture", "better_rg_fixture")
PORT = 18190


def stage(source, folder):
    """只对源盘做一次顺序遍历。写入后重读本地副本，防止半份权重进入 ComfyUI。"""
    if not source.is_file() or source.suffix.lower() != ".safetensors":
        raise ValueError("Expected one local .safetensors file")
    info = source.stat()
    if info.st_size == 0 or shutil.disk_usage(folder).free < info.st_size + (3 << 30):
        raise ValueError("Expected non-empty weights and space for weights plus 3 GiB")
    models = folder / "weights"
    models.mkdir()
    destination = models / ALIAS
    digest = hashlib.sha256()
    start = time.monotonic()
    with source.open("rb") as src, destination.open("xb") as dst:
        while block := src.read(4 << 20):
            digest.update(block)
            dst.write(block)
    with destination.open("rb") as saved:
        match = hashlib.file_digest(saved, "sha256").digest() == digest.digest()
    if (not match or destination.stat().st_size != info.st_size or
            source.stat().st_mtime_ns != info.st_mtime_ns):
        raise IOError("Local copy or original changed during staging")
    print(f"sequential_copy bytes={info.st_size} sha256=match seconds={time.monotonic()-start:.2f}", flush=True)
    # JSON 是 YAML 的子集。使用绝对路径，目录中的空格和特殊字符不依赖命令行转义。
    config = folder / "models.yaml"
    config.write_text(json.dumps({"sdxl_local": {"base_path": models.as_posix(),
                                                 "checkpoints": "."}}, ensure_ascii=False), "utf8")
    return config


def wait_ready(proc):
    """端口监听早于目录加载的环境中，等待本次副本实际出现在加载器列表。"""
    deadline = time.monotonic() + 180
    while time.monotonic() < deadline:
        if proc.poll() is not None:
            raise RuntimeError(f"Isolated backend exited with {proc.returncode}")
        try:
            url = f"http://127.0.0.1:{PORT}/object_info/CheckpointLoaderSimple"
            with urlopen(url, timeout=5) as response:
                loader = json.load(response)["CheckpointLoaderSimple"]
            if ALIAS in loader["input"]["required"]["ckpt_name"][0] and proc.poll() is None:
                return
        except (URLError, TimeoutError, ConnectionError):
            pass
        time.sleep(1)
    raise TimeoutError("Local checkpoint was not registered")


def verify_upload(folder, result):
    """只查本次隔离输入目录。RGB 相同的 PNG 仍可能在重编码时丢失元数据。"""
    uploads = list((folder / "input").rglob("Better-CUI-*.png"))
    if len(uploads) != 1 or uploads[0].read_bytes() != result.read_bytes():
        raise RuntimeError("Expected exactly one byte-identical upload of the generated PNG")
    return f"isolated_upload=byte_match file_bytes={result.stat().st_size}"


def verify_split(lines):
    """两次独立提交均需命中回调，并且八步各有两次 U-Net 前向。复用图没有模型。"""
    reports = [json.loads(line.removeprefix("BCUI_INFERENCE ")) for line in lines
               if line.startswith("BCUI_INFERENCE ")]
    if len(reports) != 2 or any(r.get("split_cfg") is not True or r.get("unet") != 16
                                for r in reports):
        raise RuntimeError("Expected two independent split CFG runs of 16 forwards each")


@contextmanager
def local_backend(folder, config, cuda, *, split_cfg=False, reserve_vram=1.0):
    """只终止本次创建的 Python 子进程。直接使用基础解释器，避免 Windows
    虚拟环境的重定向启动器退出时，实际监听的进程仍占用临时副本。
    """
    if not math.isfinite(reserve_vram) or reserve_vram < 0:
        raise ValueError("Expected a non-negative finite VRAM reservation")
    user = folder / "user"
    user.mkdir()
    packages = VENV / "Lib/site-packages"
    env = {**os.environ, "PYTHONPATH": os.pathsep.join(map(str, (cuda, packages))),
           "BETTER_CUI_TEST_SPLIT_CFG": "1" if split_cfg else "0",
           "PYTHONUTF8": "1", "PYTHONDONTWRITEBYTECODE": "1"}
    command = [sys._base_executable, "-B", "-s", SERVER / "main.py",
               "--listen", "127.0.0.1", "--port", str(PORT), "--disable-all-custom-nodes",
               "--whitelist-custom-nodes", *MODULES, "--cache-none",
               "--extra-model-paths-config", config, "--lowvram", "--reserve-vram", str(reserve_vram),
               "--disable-pinned-memory", "--preview-method", "latent2rgb", "--disable-auto-launch",
               "--disable-dynamic-vram", "--disable-cuda-malloc", "--disable-async-offload",
               # 复用成图会向 /upload/image 写文件，只允许落在本次临时目录中。
               "--input-directory", folder / "input",
               "--temp-directory", folder, "--user-directory", user,
               "--output-directory", folder / "output", "--database-url", "sqlite:///:memory:"]
    log = folder / "backend.log"
    with log.open("xb") as stream:
        proc = subprocess.Popen(command, cwd=ROOT, env=env, stdout=stream, stderr=subprocess.STDOUT,
                                creationflags=subprocess.CREATE_NO_WINDOW)
        try:
            wait_ready(proc)
            yield
        finally:
            if proc.poll() is None:
                proc.terminate()
            proc.wait(timeout=30)
            lines = log.read_text("utf8", errors="replace").splitlines()
            for line in lines:
                if "Prompt executed in " in line or line.startswith("BCUI_INFERENCE "):
                    print(line)
                if "Model storage policy:" in line:
                    print(line.split(" paths=")[0])
            if sys.exc_info()[0] is not None:
                print("\n".join(lines[-8:]), file=sys.stderr)

    # 子进程失败时保留原始异常，只有正常结束才核查完整的两次采样。
    if split_cfg:
        verify_split(lines)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("source", type=Path)
    parser.add_argument("--cuda", type=Path, required=True, help="Isolated CUDA Python dependencies")
    parser.add_argument("--scratch", type=Path,
                        help="Existing folder for disposable backend files and the metrics build")
    parser.add_argument("--megapixel", action="store_true",
                        help="Run the isolated nested 1024 x 1024 probe in a hidden window")
    parser.add_argument("--reuse-input", action="store_true",
                        help="After --megapixel, re-upload only the generated PNG to the isolated input directory")
    parser.add_argument("--split-cfg", action="store_true",
                        help="For the 8-step megapixel fixture, evaluate CFG branches separately")
    parser.add_argument("--reserve-vram", type=float, default=1.0,
                        help="GiB to reserve on the isolated server (default 1)")
    args = parser.parse_args()
    if not math.isfinite(args.reserve_vram) or args.reserve_vram < 0:
        parser.error("--reserve-vram requires a non-negative finite value")
    if args.split_cfg and not args.megapixel:
        parser.error("--split-cfg requires --megapixel")
    if args.reuse_input and not args.megapixel:
        parser.error("--reuse-input requires --megapixel")
    mode = "checkpoint-1024" if args.megapixel else "checkpoint-subgraph"
    if os.name != "nt" or Path(sys.prefix).resolve() != VENV.resolve():
        raise RuntimeError("Use target/test-venv/Scripts/python.exe on Windows")
    if TARGET.is_symlink() or TARGET.is_junction() or TARGET.resolve().parent != ROOT:
        raise RuntimeError("Expected a local project target directory")
    if not (args.cuda / "torch").is_dir() or not shutil.which("pwsh"):
        raise RuntimeError("Missing CUDA Python dependencies or PowerShell 7")
    for name in MODULES:
        path = SERVER / "custom_nodes" / name / "__init__.py"
        if not path.is_file():
            raise RuntimeError(f"Missing {name}")
        if name != "better_rg_fixture" and path.read_bytes() != Path(__file__).with_name(
                name.removeprefix("better_") + ".py").read_bytes():
            raise RuntimeError(f"Stale fixture {name}")
    for suffix in ("workflow.json", "result.png"):
        if (TARGET / (mode + "-" + suffix)).exists():
            raise FileExistsError(f"Move previous {mode} artifacts first")
    # 两个测试服务共用安装副本，避免意外干扰同一目录中的回归。
    for port in (18189, PORT):
        with socket.socket() as check:
            check.bind(("127.0.0.1", port))
    # 只清理由 TemporaryDirectory 独占的新子目录，模型源和共享构建目录不参与删除。
    scratch = args.scratch.resolve(strict=True) if args.scratch else TARGET
    if not scratch.is_dir():
        raise NotADirectoryError(scratch)
    with tempfile.TemporaryDirectory(prefix="checkpoint-local-", dir=scratch) as tmp:
        folder = Path(tmp)
        if folder.resolve().parent != scratch:
            raise RuntimeError("Unexpected staging directory")
        config = stage(args.source.resolve(strict=True), folder)
        with local_backend(folder, config, args.cuda.resolve(), split_cfg=args.split_cfg,
                           reserve_vram=args.reserve_vram):
            subprocess.run(["pwsh", "-NoProfile", "-File", ROOT / "scripts/inference.ps1",
                            "-Device", mode, *(["-ReuseInput"] if args.reuse_input else []),
                            *(["-MetricsTarget", scratch / "meter"] if args.scratch else [])],
                           cwd=ROOT, check=True,
                           env={**os.environ, "BETTER_CUI_TEST_CHECKPOINT": ALIAS,
                                "PYTHONDONTWRITEBYTECODE": "1"})
            if args.reuse_input:
                print(verify_upload(folder, TARGET / (mode + "-result.png")))
    print("temporary_model=removed backend=stopped")


if __name__ == "__main__":
    main()

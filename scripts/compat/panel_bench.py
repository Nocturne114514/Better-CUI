"""交替测量两个本机 metrics 构建的输出检查面板，工作流与目录均只读。"""
import argparse
from hashlib import sha256
import json
from pathlib import Path
import re
from statistics import median
import subprocess
from tempfile import TemporaryDirectory


def measure(exe, workflow, catalog):
    # 不接入后端。只记录计数和定时项，避免把用户文档、插件消息写进报告。
    result = subprocess.run([exe, workflow, "--catalog", catalog, "--check-branches",
                             "--probe", "--hidden"], capture_output=True)
    if result.returncode:
        raise RuntimeError(f"回放失败，退出码 {result.returncode}")
    output = result.stdout.decode("utf8")
    stats = re.search(r"branch_check outputs=(\d+) compilable=(\d+) selected=0 frames=(\d+)", output)
    memory = re.search(r"samples=(\d+) peak_local_bytes=(\d+) peak_nonlocal_bytes=(\d+)", output)
    window = re.search(r"probe: (\d+) frames in \S+s size=(\d+x\d+).*p50_ms=(\S+) p95_ms=(\S+) p99_ms=(\S+)", output)
    if not stats or not memory or not window:
        raise ValueError("缺少窗口、检查面板或 DXGI 计量，请使用 Windows metrics 构建")
    lines = [s for s in output.splitlines() if s.startswith((
        "branch_check ", "retained=", "window_max_ms=", "slowest_1pct_mean_ms ",
        "multiline_ms ", "ui=", "buffer_acquire=", "probe: ", "samples="))]
    print(*lines, sep="\n", flush=True)
    if int(memory[1]) != int(window[1]) or int(stats[3]) == 0 or int(memory[1]) == 0:
        raise ValueError("样本数与窗口提交帧数不一致，或检查面板没有绘制")
    # 两个不同的缩放比例会产生不同物理尺寸，不能并入同一组比较。
    return (stats[1], stats[2], window[2]), [float(window[i]) for i in (3, 4, 5)], tuple(map(int, memory.groups()))


def compare(before, after, workflow, catalog):
    """三个相邻配对交替换序。取每个版本三轮分位数的中位数，保留单轮波动。"""
    original = sha256(workflow.read_bytes()).digest()
    expected = None
    gaps = {"before": [], "after": []}
    for i, label in enumerate(("before", "after", "after", "before", "before", "after"), 1):
        print(f"run={i} version={label}", flush=True)
        shape, gap, usage = measure(before if label == "before" else after, workflow, catalog)
        if expected is None:
            expected = shape
        if expected != shape or sha256(workflow.read_bytes()).digest() != original:
            raise ValueError("窗口尺寸、输出数或工作流已改变，停止比较")
        if usage[1:] != (0, 0):
            raise ValueError("前端显存读数非零，请检查本轮记录")
        gaps[label].append(gap)
    for label, rows in gaps.items():
        p50, p95, p99 = map(median, zip(*rows))
        print(f"median version={label} p50_ms={p50:.2f} p95_ms={p95:.2f} p99_ms={p99:.2f}")
    print("workflow_unchanged=true submitted=0")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    for field in ("before", "after", "workflow", "catalog"):
        parser.add_argument("--" + field, type=Path, required=True)
    args = parser.parse_args()
    # 两版始终使用同一份目录副本。递归按字母排序以覆盖显式 input_order。
    with TemporaryDirectory() as temp:
        catalog = Path(temp) / "catalog.json"
        info = json.loads(args.catalog.read_text("utf-8-sig"))
        catalog.write_text(json.dumps(info, sort_keys=True), "utf-8")
        compare(args.before.resolve(), args.after.resolve(), args.workflow, catalog)


if __name__ == "__main__":
    main()

"""独立启动 CPU 服务。user、temp 和输出均位于本次临时目录，退出时清除。
直接运行会启动默认用户回归，--multi 使用独立多用户服务。--serve 保持服务用于回放。
"""
import json
import shutil
import os
from pathlib import Path
import socket
import subprocess
import sys
import tempfile
import time
from urllib.request import urlopen

ROOT = Path(__file__).resolve().parents[2]
BASE = "http://127.0.0.1:18191"


def fixture(root):
    # 文件名刻意含空格、加号和井号，确保经过 URL 编解码后仍指向同一个文件。
    workflows = root / "user/default/workflows"
    workflows.mkdir(parents=True)
    data = (ROOT / "examples/gradient.json").read_bytes()
    for name in ["渐变示例", "视频/渐变示例", "视频/镜头 A+#1", "图像/双层合成", "图像/分镜草稿",
                 "图像/日光", "图像/样式/色彩预设", "局部重绘", "遮罩试验", "空白画布", "草稿 02"]:
        dst = workflows / (name + ".json")
        dst.parent.mkdir(parents=True, exist_ok=True)
        dst.write_bytes(data)
    (workflows / "readme.txt").write_text("ignore", "utf8")
    (workflows / "执行图.json").write_bytes((ROOT / "examples/api/gradient.json").read_bytes())
    (workflows / "损坏.json").write_bytes(b"{")
    return workflows



def browser_check(workflows):
    """用原版读取 Rust 另存的文件，再走原版 storeUserData 保存副本。"""
    from playwright.sync_api import sync_playwright
    import uuid
    files = sorted((workflows / "回归").glob("文件 +#*.json"), key=lambda p: p.stat().st_mtime_ns)
    source = files[-1]
    saved = json.loads(source.read_bytes())
    assert saved["extra"]["again"] and saved["extra"]["outside"]
    dest = f"原版/回读 +#{uuid.uuid4().hex[:10]}.json"
    with sync_playwright() as pw:
        browser = pw.chromium.launch(channel="msedge", headless=True,
                                     args=["--disable-gpu", "--disable-background-networking"])
        page = browser.new_page()
        page.route("**/*", lambda r: r.continue_() if r.request.url.startswith(BASE + "/")
                   and "/prompt" not in r.request.url else r.abort())
        page.goto(BASE + "/", wait_until="domcontentloaded")
        page.wait_for_function("()=>!!window.app?.canvas && !!LiteGraph?.registered_node_types?.EmptyImage")
        result = page.evaluate("""async ([src,dst])=>{
            const files=await app.api.listUserDataFullInfo("workflows")
            if (!files.some(f=>f.path===src)) throw Error("missing Rust workflow")
            const response=await app.api.getUserData("workflows/"+src)
            const doc=await response.json()
            await app.loadGraphData(doc)
            const {output,workflow}=await app.graphToPrompt()
            const reply=await app.api.storeUserData("workflows/"+dst,workflow,
                 {overwrite:false,full_info:true,stringify:true,throwOnError:true})
            return JSON.parse(JSON.stringify({output,workflow,ok:reply.ok,files:files.length}))
        }""", [source.relative_to(workflows).as_posix(), dest])
        browser.close()
    assert result["ok"] and json.loads((workflows / dest).read_bytes()) == result["workflow"]
    assert len(result["workflow"]["nodes"]) == len(saved["nodes"]) == 6
    assert len(result["workflow"]["links"]) == len(saved["links"]) == 5
    ref = json.loads((ROOT / "examples/api/gradient.json").read_bytes())
    def inputs(prompt):
        return {k: (v["class_type"], v["inputs"]) for k, v in prompt.items()}
    assert inputs(ref) == inputs(result["output"])
    assert saved == json.loads(source.read_bytes())
    print("library_browser rust_opened=true nodes=6 links=5 inputs=match saved=true submitted=0", flush=True)
    return dest


def run_tests(workflows, browser_path=None):
    env = dict(os.environ, BETTER_CUI_LIBRARY_TEST=str(workflows))
    # 单用户服务与多用户服务有各自的端口和临时数据，避免相互依赖。
    env.pop("BETTER_CUI_LIBRARY_BROWSER", None)
    filt = "app::library::tests"
    if browser_path:
        env["BETTER_CUI_LIBRARY_BROWSER"] = browser_path
        filt += "::library_browser_saved"
    subprocess.run(["cargo", "test", "--release", "--features", "metrics", "--locked", "--",
                    filt, "--include-ignored", "--skip", "library_multi_user",
                    "--skip", "library_browser_profile", "--test-threads=1", "--nocapture"],
                   env=env, check=True)


def multi_fixture(root):
    """两个用户的文件同名、内容不同。只在第一个用户下预置收藏。"""
    users = {"studio_a": "镜头组", "studio_b": "原画组"}
    workflows = fixture(root)
    first = root / "user/studio_a/workflows"
    first.parent.mkdir()
    workflows.rename(first)
    second = root / "user/studio_b/workflows"
    shutil.copytree(first, second)
    doc = json.loads((second / "渐变示例.json").read_bytes())
    doc["nodes"][0]["pos"][0] = 4242
    (second / "渐变示例.json").write_text(json.dumps(doc), "utf8")
    (second / "原画专用.json").write_text(json.dumps(doc), "utf8")
    (first / ".index.json").write_text(json.dumps({"favorites": [
        "workflows/视频/镜头 A+#1.json", "workflows/尚未同步.json"], "preserve": [1, 2]}), "utf8")
    (root / "user/users.json").write_text(json.dumps(users), "utf8")
    return first


def main():
    os.chdir(ROOT)
    with tempfile.TemporaryDirectory(prefix="workflow-fixture-", dir=ROOT / "target") as temp:
        root = Path(temp)
        multi = "--multi" in sys.argv
        workflows = multi_fixture(root) if multi else fixture(root)
        port = 18192 if multi else 18191
        base = f"http://127.0.0.1:{port}"
        with socket.socket() as sock:
            sock.bind(("127.0.0.1", port))
        args = [sys.executable, "-B", "-s", "target/comfy-test/main.py", "--cpu",
                "--listen", "127.0.0.1", "--port", str(port), "--disable-all-custom-nodes",
                "--disable-auto-launch", "--user-directory", root / "user",
                "--temp-directory", root / "temp", "--output-directory", root / "output",
                "--input-directory", root / "input", "--database-url", "sqlite:///:memory:"]
        if multi:
            args.append("--multi-user")
        proc = subprocess.Popen(args, creationflags=getattr(subprocess, "CREATE_NO_WINDOW", 0))
        try:
            deadline = time.monotonic() + 100
            while time.monotonic() < deadline and proc.poll() is None:
                try:
                    route = "/users" if multi else "/userdata?dir=workflows&recurse=true"
                    with urlopen(base + route, timeout=2) as response:
                        data = json.load(response)
                        if multi:
                            if data["users"].get("studio_a") == "镜头组":
                                break
                        elif "视频/镜头 A+#1.json" in data:
                            break
                except OSError:
                    pass
                time.sleep(.25)
            else:
                raise RuntimeError("独立服务未启动")
            print("workflow_fixture=ready", flush=True)
            if "--serve" in sys.argv:
                print(workflows, flush=True)
                # 提供有界测试窗口。仅接受同一临时目录中的停止标记。
                deadline = time.monotonic() + 1800
                while time.monotonic() < deadline and proc.poll() is None and not (root / "stop").exists():
                    time.sleep(.3)
            elif multi:
                from workflow_profiles import verify
                verify(workflows)
            else:
                run_tests(workflows)
                run_tests(workflows, browser_check(workflows))
        finally:
            if proc.poll() is None:
                proc.terminate()
            proc.wait(timeout=15)


if __name__ == "__main__":
    main()

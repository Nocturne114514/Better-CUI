"""在临时 CPU 服务上对照原版任务列表和 Rust 只读文档，绝不发送用户内容。"""
import json
import os
import re
from pathlib import Path
import subprocess
from tempfile import TemporaryDirectory
from urllib.parse import urlencode
from urllib.request import urlopen

from playwright.sync_api import sync_playwright

from job_gallery import submit
from node_stars import ROOT, URL, check


def fetch(path):
    with urlopen(URL + path, timeout=15) as r:
        return json.load(r)


def original(account, ids):
    """直接取本机 1.58.5 队列的摘要、清单顺序和首选项，避免自行推断 JS 键序。"""
    with sync_playwright() as pw:
        browser = pw.chromium.launch(channel="msedge", headless=True,
            args=["--disable-gpu", "--disable-background-networking"])
        page = browser.new_page(locale="zh-CN")
        page.route("**/*", lambda r: r.continue_() if r.request.url.startswith(URL + "/")
                   and "/prompt" not in r.request.url else r.abort())
        page.add_init_script(f"localStorage['Comfy.userId']={json.dumps(account)};localStorage['Comfy.userName']='镜头组'")
        page.goto(URL, wait_until="domcontentloaded")
        page.wait_for_function("""()=>{
            window.q=document.querySelector('[data-v-app]')?.__vue_app__?.config.globalProperties.$pinia?._s.get("queue")
            return !!window.q?.updateFresh
        }""")
        ref = page.evaluate("""async ids=>{
            await q.updateFresh()
            const {m:getOutputsForTask,l:findActiveIndex}=await import('/assets/assetsStore-CNs-aY4K.js')
            const {r:resultItemUrl}=await import('/assets/resultItemUrl-Bit5dhJt.js')
            const out=[]
            for(const id of ids){
                const task=q.historyTasks.find(t=>t.jobId===id)
                const p=task.previewOutput
                const list=await getOutputsForTask(task)
                out.push({id,short:p.content,cut:p.truncated,
                    active:p.content!==undefined?0:findActiveIndex(list,resultItemUrl(p)),
                    assets:list.map(x=>[String(x.nodeId),x.filename])})
            }
            return out
        }""", ids)
        browser.close()
        return ref


def exercise(user, account, env):
    def node(kind, **inputs):
        return {"class_type": kind, "inputs": inputs}

    def file(ext, text):
        return node("SaveText", text=text, format=ext, filename_prefix="说明/测试 A+#")

    # 先提交混合任务。纯文本最后提交，首行点击必须命中零个文件的那一项。
    payload = json.dumps({"镜头": 12, "时长": 3.5, "备注": "原件包含缩进与换行"}, ensure_ascii=False)
    mixed = submit({
        "31": file("json", payload),
        "22": file("md", "# 分镜草稿\n\n保留 **Markdown** 与 [未打开的链接](https://invalid.example/)。"),
        "7": file("txt", "第 1 行\r\n第二行 + #\n\n末尾\n"),
        "10": node("SaveImage", images=["2",0], filename_prefix="图像"),
        "2": node("EmptyImage", width=160, height=128, batch_size=1, color=0x375A92),
    })
    saved = submit({"16": file("json", payload)})
    body = "分镜清单 · 第三幕\n\n" + "".join(
        f"{i:03}   山谷的雾气渐渐散开。镜头向左移动，远处出现一座桥。  {i/10:.1f} s\n"
        for i in range(520)) + "结尾 ✓ 完整内容"
    pure = submit({"11": node("PreviewAny", source=body)})
    ref = original(account, [pure, saved, mixed])
    assert ref[0]["short"] == body[:1024] and ref[0]["cut"] is True
    assert [x[0] for x in ref[2]["assets"]] == ["7", "10", "22", "31"], ref[2]
    assert ref[2]["active"] == 1 and ref[1]["assets"][0][0] == "16"
    assert fetch("/api/jobs/" + pure)["outputs"]["11"]["text"] == [body]
    ref[0]["contents"] = [body]
    for job in ref[1:]:
        entry = fetch("/api/jobs/" + job["id"])
        job["contents"] = []
        for node_id, name in job["assets"]:
            if name.endswith(".png"):
                job["contents"].append(None)
                continue
            desc, = entry["outputs"][node_id]["files"]
            assert desc["filename"] == name
            with urlopen(URL + "/view?" + urlencode(desc), timeout=15) as response:
                job["contents"].append(response.read().decode("utf8"))
    assert json.loads(ref[1]["contents"][0]) == json.loads(payload) and ref[1]["contents"][0] != payload
    print("original_text summary=1024 chars=",len(body),"mixed=[7,10,22,31] active=1 json=formatted",flush=True)
    path = user.parent / "texts.json"
    path.write_text(json.dumps(ref,ensure_ascii=False),"utf8")
    subprocess.run(["cargo","test","--offline","--locked","--release","--features","metrics",
        "history_text_click","--","--ignored","--nocapture","--test-threads=1"],cwd=ROOT,
        check=True,env={**env,"BETTER_CUI_JOB_TEXT":str(path)})
    if "BETTER_CUI_JOB_QA" in os.environ:
        qa = Path(os.environ["BETTER_CUI_JOB_QA"])
        exe = qa/"meter/release/Better-CUI.exe"
        for tag, job in [("long",pure), ("json",saved), ("mixed",mixed)]:
            args = ["--job-output",job,"--server",URL]
            for program, suffix in [(exe,"metrics"),(ROOT/"target/release/Better-CUI.exe","standard")]:
                subprocess.run([program,*args,"--render",qa/f"{tag}-{suffix}.png"],cwd=ROOT,env=env,check=True)
            assert (qa/f"{tag}-metrics.png").read_bytes() == (qa/f"{tag}-standard.png").read_bytes()
            if job!=saved:
                result = subprocess.run([exe,*args,"--probe-hidden"],cwd=ROOT,env=env,check=True,
                    stdout=subprocess.PIPE,encoding="utf8")
                print(result.stdout,flush=True)
                pages = re.search(r"job_text_pages=(\d+) max_scroll=(\d+)",result.stdout)
                assert pages and int(pages[1]) == 3 and (job!=pure or int(pages[2])>1000)
                assert "peak_local_bytes=0 peak_nonlocal_bytes=0" in result.stdout
        print("job_text snapshots=3 identical",flush=True)
    assert set(fetch("/history")) == {mixed, saved, pure}
    print("job_text resubmissions=0",flush=True)


if __name__ == "__main__":
    with TemporaryDirectory(prefix="better-cui-text-") as tmp:
        check(Path(tmp), exercise)

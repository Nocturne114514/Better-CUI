"""用隔离 CPU 服务验证原版和 Rust 的任务结果顺序，不打开用户工作流。"""
import json
import os
from pathlib import Path
import subprocess
from tempfile import TemporaryDirectory
import time
from urllib.request import Request, urlopen

from playwright.sync_api import sync_playwright
from node_stars import ROOT, URL, check


def sample():
    # 同一执行图同时生成临时预览和有文件名的输出，代表图不在列表首位。
    # 节点以非数字序序列化，以便区分 JS 对整数属性名的枚举顺序。
    def node(kind, **inputs):
        return {"class_type":kind, "inputs":inputs}
    graph = {
        "37":node("SaveImage", images=["5",0], filename_prefix="演示/深海 A+#"),
        "12":node("PreviewImage", images=["9",0]),
        "6":node("PreviewImage", images=["5",0]),
        "1":node("EmptyImage", width=768, height=512, batch_size=1, color=0x191A47),
        "2":node("EmptyImage", width=768, height=512, batch_size=1, color=0x3BDEC8),
        "3":node("SolidMask", value=1.0, width=768, height=512),
        "4":node("FeatherMask", mask=["3",0], left=768, top=0, right=0, bottom=0),
        "5":node("ImageCompositeMasked", destination=["1",0], source=["2",0], mask=["4",0],
                 x=0, y=0, resize_source=False),
        "7":node("ImageInvert", image=["5",0]),
        "8":node("ImageFlip", image=["5",0], flip_method="y-axis: horizontally"),
        "9":node("ImageBatch", image1=["7",0], image2=["8",0]),
    }
    return submit(graph)


def submit(graph):
    with urlopen(Request(URL+"/prompt",data=json.dumps({"prompt":graph}).encode(),
                         headers={"Content-Type":"application/json"}),timeout=10) as r:
        job=json.load(r)["prompt_id"]
    for _ in range(120):
        with urlopen(URL+"/api/jobs/"+job,timeout=10) as r:
            result=json.load(r)
        if result["status"]=="completed":
            return job
        assert result["status"] in ("pending","in_progress"),result["status"]
        time.sleep(.2)
    raise TimeoutError("测试图未完成")


def original(account,job):
    with sync_playwright() as pw:
        browser = pw.chromium.launch(channel="msedge", headless=True,
            args=["--disable-gpu", "--disable-background-networking"])
        page=browser.new_page(viewport={"width":1600,"height":1000},locale="zh-CN")
        page.route("**/*",lambda r:r.continue_() if r.request.url.startswith(URL+"/")
                   and "/prompt" not in r.request.url else r.abort())
        page.add_init_script(f"localStorage['Comfy.userId']={json.dumps(account)};localStorage['Comfy.userName']='镜头组'")
        page.goto(URL,wait_until="domcontentloaded")
        page.wait_for_function("""()=>{
            const stores=document.querySelector('[data-v-app]')?.__vue_app__?.config.globalProperties.$pinia?._s
            window.q=stores?.get("queue")
            return !!window.q?.updateFresh
        }""")
        # 原版 1.58.5 队列 onViewItem 使用的两个函数。直接读运行时模块的实际结果。
        ref=page.evaluate("""async job=>{
            await q.updateFresh()
            const {m:getOutputsForTask,l:findActiveIndex}=await import('/assets/assetsStore-CNs-aY4K.js')
            const {r:resultItemUrl}=await import('/assets/resultItemUrl-Bit5dhJt.js')
            const item=q.historyTasks.find(t=>t.jobId===job)
            const results=await getOutputsForTask(item)
            return {active:findActiveIndex(results,resultItemUrl(item.previewOutput)),
                assets:results.map(t=>[String(t.nodeId),t.filename])}
        }""",job)
        browser.close()
    assert [node for node,_ in ref["assets"]]==["6","12","12","37"] and ref["active"]==3,ref
    print("original_history", [row[0] for row in ref["assets"]],"active",ref["active"],flush=True)
    return ref


def exercise(user,account,env):
    job=sample()
    ref=original(account,job)
    path=user.parent/"results.json"
    path.write_text(json.dumps({**ref,"id":job}),"utf8")
    subprocess.run(["cargo","test","--offline","--locked","--release","--features","metrics","history_media",
                    "--","--ignored","--nocapture","--test-threads=1"],cwd=ROOT,check=True,
                   env={**env,"BETTER_CUI_JOB_RESULTS":str(path)})
    # 可选截图和独立窗口测量共用这次任务，不重复提交。
    if "BETTER_CUI_JOB_QA" in os.environ:
        qa=Path(os.environ["BETTER_CUI_JOB_QA"])
        args=["--job-output",job,"--server",URL]
        for exe,out in [(ROOT/"target/release/Better-CUI.exe","ordinary.png"),(qa/"meter/release/Better-CUI.exe","meter.png")]:
            subprocess.run([exe,*args,"--render",qa/out],cwd=ROOT,check=True,env=env)
        assert (qa/"ordinary.png").read_bytes()==(qa/"meter.png").read_bytes()
        subprocess.run([exe,*args,"--probe-hidden"],cwd=ROOT,check=True,env=env)
    with urlopen(URL+"/history",timeout=10) as r:
        assert list(json.load(r))==[job]
    print("history_media original_unchanged=1 resubmitted=0", flush=True)
    if "BETTER_CUI_JOB_QA" in os.environ:
        # 这个单独的任务只用本机内置节点。三个输出均由同一窗口切换，包含静音音轨。
        def node(kind, **inputs):
            return {"class_type":kind,"inputs":inputs}
        mixed = submit({
            "1":node("EmptyImage",width=256,height=160,batch_size=2,color=0x426995),
            "2":node("ImageInvert",image=["1",0]),
            "3":node("ImageBatch",image1=["1",0],image2=["2",0]),
            "4":node("CreateVideo",images=["3",0],fps=4.0),
            "5":node("EmptyAudio",duration=1.0,sample_rate=44100,channels=2),
            "6":node("SaveVideo",video=["4",0],filename_prefix="clip",**{"format":"mp4","format.codec":"auto"}),
            "7":node("SaveAudio",audio=["5",0],filename_prefix="silent"),
            "8":node("PreviewImage",images=["1",0]),
        })
        with urlopen(URL+"/api/jobs/"+mixed,timeout=10) as r:
            detail=json.load(r)
        extensions=sorted(x["filename"].rsplit(".",1)[-1] for group in detail["outputs"].values()
            for items in group.values() if isinstance(items,list) for x in items if isinstance(x,dict) and "filename" in x)
        assert extensions==["flac","mp4","png","png"],extensions
        print("mixed_history extensions",extensions,flush=True)
        subprocess.run([exe,"--job-output",mixed,"--server",URL,"--probe-hidden"],cwd=ROOT,check=True,env=env)
        with urlopen(URL+"/history",timeout=10) as r:
            assert set(json.load(r))=={job,mixed}
        print("mixed_history resubmitted=0",flush=True)


if __name__=="__main__":
    with TemporaryDirectory(prefix="better-cui-job-") as tmp:
        check(Path(tmp),exercise)

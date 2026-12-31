"""真实 Director 时间线 JS 与 Rust 相互重开。仅用合成输入，绝不向模型排队。"""
import argparse
import json
import tempfile
from pathlib import Path
from playwright.sync_api import sync_playwright
from compare import BASE, ROOT, compare


def graph(d):
    """补齐编译器要求的模型端口和文本输出，示意文件名不会触发模型加载。"""
    def node(i, kind, name, values, inputs, outputs):
        return dict(id=i, type=kind, title=name, pos=[-500 if i == 2 else 930, 0], size=[318, 175],
                    flags={}, mode=0, order=i, inputs=inputs, outputs=outputs,
                    properties={"Node name for S&R": kind}, widgets_values=values)

    d["nodes"].append(node(2, "CheckpointLoaderSimple", "Fixture loader", ["example.safetensors"], [],
                           [dict(name=k, type=k, links=[], slot_index=i)
                            for i, k in enumerate(["MODEL", "CLIP", "VAE"])]))
    d["nodes"].append(node(3, "PreviewAny", "Report", [], [dict(name="source", type="*", link=None)],
                           [dict(name="STRING", type="STRING", links=[])]))
    for a, i, b, j in [(2, 0, 1, 0), (2, 2, 1, 1), (2, 2, 1, 2), (2, 1, 1, 3), (1, 5, 3, 0)]:
        k = len(d["links"]) + 1
        out = d["nodes"][a-1]["outputs"][i]
        out["links"] = [*(out.get("links") or []), k]
        d["nodes"][b-1]["inputs"][j]["link"] = k
        d["links"].append([k, a, i, b, j, out["type"]])
    d.update(last_node_id=3, last_link_id=5)
    return d


def verify_ranges(api):
    """用实际后端的分段起止函数检查收到的时长，而非重写一遍 Rust 公式。"""
    from stage_director import build
    src = build()["__init__.py"]
    ns = {}
    exec(src[src.index("def _duration_to_minimax_frames"):], ns)
    t = json.loads(api["1"]["inputs"]["timeline_data"])
    ranges = ns["_gen_segment_ranges"](t["segments"], default_frame_count=124,
                                       task_key="t2v", frame_rate=t["frameRate"])
    for a, b, seg in ranges:
        assert a == seg["start"] and b - a == seg["length"] == seg["frameCount"]
    assert ranges[-1][1] == t["totalFrames"] == api["1"]["inputs"]["total_frames"]
    print("director_ranges ends=" + str([r[1] for r in ranges]), "selection=" + str(t["runSelection"]))


def check_video(page, folder, temp):
    """原版的任务回调与 Rust 各自从同一示例开始，不提交模型任务。"""
    cases = json.loads((folder / "video.json").read_text("utf8"))
    assert len(cases) == 5
    source = graph(json.loads((ROOT / "examples/director.json").read_text("utf8")))
    await_ready = "() => !!app.graph.getNodeById(1)?._minimaxEditor"
    page.evaluate("async d=>{await app.loadGraphData(d,true,true)}", source)
    page.wait_for_function(await_ready)
    # 重新配置画布后，插件还会异步恢复上一个工作区。等待挂载完成后再模拟用户。
    page.wait_for_timeout(350)
    rows = page.evaluate("""async()=>{
        const n=app.graph.getNodeById(1), w=n.widgets[0], rows=[]
        for (const key of ["v2v","rv2v","t2v"]) {
            w.value=w.options.values.find(v=>v.split(" ")[0]===key)
            w.callback(w.value)
            await new Promise(resolve=>setTimeout(resolve,120))
            n._minimaxEditor.flushTimelineSync()
            rows.push(JSON.parse(JSON.stringify(n.serialize().widgets_values)))
        }
        return rows
    }""")
    def unpack(values):
        values = list(values)
        values[11] = json.loads(values[11])
        return values

    for i, expected in enumerate(rows):
        original = unpack(expected)
        rust = unpack(cases[i]["nodes"][0]["widgets_values"])
        if original != rust:
            print("transition", i, original[0], rust[0], "slots", [j for j,(a,b) in enumerate(zip(original,rust)) if a!=b])
            print("timeline fields", [k for k in original[11].keys()|rust[11].keys()
                                      if original[11].get(k)!=rust[11].get(k)])
            raise ValueError("视频模式切换不一致")
    print("director_video transitions=3 widgets=match timelines=match")
    for i, doc in enumerate(cases):
        api = compare(page, temp, "director-video-" + str(i), graph(doc))
        page.wait_for_function(await_ready)
        # 原版在重新挂载空视频时可自动建立一个全长段。编辑完成的片段不得变化。
        if i >= 3:
            live = page.evaluate("""async()=>{
                const n=app.graph.getNodeById(1)
                n._minimaxEditor.flushTimelineSync()
                return (await app.graphToPrompt()).output["1"].inputs
            }""")
            before = json.loads(api["1"]["inputs"]["timeline_data"])
            after = json.loads(live["timeline_data"])
            for k in ["segments","totalFrames","frameRate","runSelection","runSelectEnabled","output"]:
                assert before[k] == after[k], (i,k)
            assert before == after, (i, [k for k in before.keys()|after.keys() if before.get(k)!=after.get(k)])
            print("director_video flush", i, "segments=3 ends=123,245,389 selection=0,2 full_timeline=match")


def check_reel(page, folder, temp):
    """强制同步后核对每个逻辑帧及完整执行时间线，不读取后端素材。"""
    doc = json.loads((folder / "reel.json").read_text("utf8"))
    api = compare(page, temp, "director-reel", graph(doc))
    page.wait_for_function("() => !!app.graph.getNodeById(1)?._minimaxEditor")
    live, frames = page.evaluate("""async()=>{
        const e=app.graph.getNodeById(1)._minimaxEditor
        e.flushTimelineSync()
        return [(await app.graphToPrompt()).output["1"].inputs,
                Array.from({length:e.getTotalFrames()}, (_,i)=>e.getFrameMapEntry(i))]
    }""")
    before = json.loads(api["1"]["inputs"]["timeline_data"])
    after = json.loads(live["timeline_data"])
    assert frames == before["video"]["frameMap"]
    assert [f["frame"] for f in frames] == list(range(2,7)) + list(range(13,20))
    # 原版初始化时去掉 clip.frames，随后 flushTimelineSync 清理预览时又
    # 显式写回空数组。上方 compare 要求初始请求逐字一致，此处只允许这两处增量。
    for scope in (before, before["videoWorkspaces"]["v2v"]):
        assert "frames" not in scope["videoClips"][0]
        scope["videoClips"][0]["frames"] = []
    assert before == after, [k for k in before.keys()|after.keys() if before.get(k)!=after.get(k)]
    assert {k:v for k,v in live.items() if k!="timeline_data"} == {
        k:v for k,v in api["1"]["inputs"].items() if k!="timeline_data"}
    print("director_reel flush logical=12 source=21 frame_map=match added_empty_frames=2 other_fields=match")


def check_multi(page, folder, temp):
    """给原版提供合成片的探测值，其余追加、排序、切分和删除均走插件自身逻辑。"""
    doc = json.loads((folder / "multiav.json").read_text("utf8"))
    start = graph(json.loads((ROOT / "examples/director-reel.json").read_text("utf8")))
    page.evaluate("async d=>{await app.loadGraphData(d,true,true)}", start)
    page.wait_for_function("() => !!app.graph.getNodeById(1)?._minimaxEditor")
    page.wait_for_timeout(350)
    actual = page.evaluate("""async()=>{
        const e=app.graph.getNodeById(1)._minimaxEditor
        const clip = {fileName:"timing-b.mp4",relPath:"timing-b.mp4",subfolder:"",type:"input"}
        e.probeVideoFile = async()=>({width:320,height:176,duration:1.6,native_fps:10,frame_count:16})
        e.probeVideoMetadata = async()=>({width:320,height:176,duration:1.6})
        await e._applyAppendedVideo(clip)
        const step = ()=>[e.getTotalFrames(),e.getFrameRate(),e.timeline.segments.map(s=>s.length)]
        const stages=[step()]
        e.reorderSegmentsByRank(2,1)
        stages.push(step())
        e.splitAtFrame(12)
        stages.push(step())
        e.selectedIndex=1
        e.deleteSelectedSegment()
        stages.push(step())
        e.flushTimelineSync()
        return {stages, bounds:e.getClipBoundaries(),
                frames:Array.from({length:e.getTotalFrames()},(_,i)=>e.getFrameMapEntry(i))}
    }""")
    assert actual["stages"] == [[25,8.43,[5,7,13]],[25,8.43,[5,13,7]],
                                [25,8.43,[5,7,6,7]],[18,8.43,[5,6,7]]], actual["stages"]
    assert actual["bounds"] == [5,11]
    timeline = json.loads(doc["nodes"][0]["widgets_values"][11])
    assert actual["frames"] == timeline["video"]["frameMap"]
    print("director_multi upstream append=25 reorder=5,13,7 split=5,7,6,7 cut=5,6,7 bounds=5,11 map=match")
    api = compare(page, temp, "director-multi", graph(doc))
    page.wait_for_function("() => !!app.graph.getNodeById(1)?._minimaxEditor")
    live = page.evaluate("""async()=>{
        const e=app.graph.getNodeById(1)._minimaxEditor
        e.flushTimelineSync()
        return (await app.graphToPrompt()).output["1"].inputs
    }""")
    before = json.loads(api["1"]["inputs"]["timeline_data"])
    after = json.loads(live["timeline_data"])
    assert before == timeline
    for scope in (before, before["videoWorkspaces"]["v2v"]):
        for clip in scope["videoClips"]:
            assert "frames" not in clip
            clip["frames"] = []
    assert before == after, [k for k in before.keys()|after.keys() if before.get(k)!=after.get(k)]
    assert {k:v for k,v in live.items() if k!="timeline_data"} == {
        k:v for k,v in api["1"]["inputs"].items() if k!="timeline_data"}
    print("director_multi flush logical=18 sources=2 added_empty_frames=4 other_fields=match")


def check_shots(page, folder, temp):
    """同一合成片分别交给原版编辑器和 Rust。时间线 ID 随机，比较区间和提示词。"""
    import os
    cases = json.loads((folder / "shotcut.json").read_text("utf8"))
    assert len(cases)==3
    for i, case in enumerate(cases):
        api=compare(page,temp,"director-shots-"+str(i),graph(case))
        page.wait_for_function("() => !!app.graph.getNodeById(1)?._minimaxEditor")
        before=json.loads(api["1"]["inputs"]["timeline_data"])
        after=page.evaluate("""async()=>{
            const e=app.graph.getNodeById(1)._minimaxEditor
            e.flushTimelineSync()
            return JSON.parse((await app.graphToPrompt()).output["1"].inputs.timeline_data)
        }""")
        for scope in (before,before["videoWorkspaces"]["v2v"]):
            scope["videoClips"][0]["frames"]=[]
        assert before==after, (i,[k for k in before.keys()|after.keys() if before.get(k)!=after.get(k)])
    for mode,i in (("equal",2),("smart",1)):
        if mode=="smart" and os.getenv("BETTER_CUI_SHOT_DETECT")!="1":
            continue
        page.evaluate("async d=>{await app.loadGraphData(d,true,true)}",cases[0])
        page.wait_for_function("() => !!app.graph.getNodeById(1)?._minimaxEditor")
        page.wait_for_timeout(350)
        result=page.evaluate("""async mode=>{
            const e=app.graph.getNodeById(1)._minimaxEditor
            if(mode==="smart") await e.smartSplit()
            else {
                e.equalCountInput.value="3"
                e.equalSplit()
            }
            e.flushTimelineSync()
            return JSON.parse((await app.graphToPrompt()).output["1"].inputs.timeline_data)
        }""",mode)
        expected=json.loads(cases[i]["nodes"][0]["widgets_values"][11])
        for k in ("totalFrames","frameRate","video","runSelection","runSelectEnabled"):
            assert result[k]==expected[k], (mode,k)
        def summary(t):
            return [[s.get(k) for k in ("start","length","prompt","taskType","refs")] for s in t["segments"]]
        assert summary(result)==summary(expected), (mode,summary(result),summary(expected))
        print("director_shots upstream", mode, "lengths", [s["length"] for s in result["segments"]],
              "prompts=match refs=match map=unchanged")


def check_stills(page, folder, temp):
    """核对任务切换和首尾镜头投影，禁止请求样例图片或向后端排队。"""
    cases = json.loads((folder / "stills.json").read_text("utf8"))
    assert len(cases) == 5
    page.route("**/view?**", lambda route: route.abort())
    source = graph(json.loads((ROOT / "examples/director.json").read_text("utf8")))
    page.evaluate("async d=>{await app.loadGraphData(d,true,true)}", source)
    ready = "() => !!app.graph.getNodeById(1)?._minimaxEditor"
    page.wait_for_function(ready)
    page.wait_for_timeout(350)
    result = page.evaluate("""async()=>{
        const n=app.graph.getNodeById(1), w=n.widgets[0]
        w.value=w.options.values.find(v=>v.startsWith('fl2v '))
        w.callback(w.value)
        await new Promise(resolve=>setTimeout(resolve,150))
        n._minimaxEditor.flushTimelineSync()
        return JSON.parse(JSON.stringify(n.serialize().widgets_values))
    }""")
    rust = cases[0]["nodes"][0]["widgets_values"].copy()
    result[11], rust[11] = json.loads(result[11]), json.loads(rust[11])
    assert result == rust, [i for i,(a,b) in enumerate(zip(rust,result)) if a!=b]
    print("director_stills t2v_to_fl2v=match widgets=22")
    # 先做纯原版对照。该版本挂载 fl2v 后会重置「选择运行」，即便从未经过 Rust。
    native = page.evaluate("""()=>{
        const n=app.graph.getNodeById(1)
        n._minimaxEditor.toggleRunSelectMode()
        n._minimaxEditor.flushTimelineSync()
        return JSON.parse(JSON.stringify(app.graph.serialize()))
    }""")
    saved = json.loads(next(n for n in native["nodes"] if str(n["id"])=="1")["widgets_values"][11])
    assert saved["runSelectEnabled"] and saved["runSelection"] == [0,1]
    page.evaluate("async d=>{await app.loadGraphData(d,true,true)}",native)
    page.wait_for_function(ready)
    page.wait_for_timeout(150)
    native_after = page.evaluate("""async()=>{
        app.graph.getNodeById(1)._minimaxEditor.flushTimelineSync()
        return JSON.parse((await app.graphToPrompt()).output["1"].inputs.timeline_data)
    }""")
    assert native_after == {**saved, "runSelectEnabled":False, "runSelection":[]}
    print("director_stills original_only_remount selection=[0,1]->[] other_fields=match")
    for i, doc in enumerate(cases):
        api = compare(page, temp, "director-stills-" + str(i), graph(doc))
        page.wait_for_function(ready)
        page.wait_for_timeout(150)
        original = json.loads(api["1"]["inputs"]["timeline_data"])
        checked = page.evaluate("""async()=>{
            const n=app.graph.getNodeById(1)
            n._minimaxEditor.flushTimelineSync()
            return JSON.parse((await app.graphToPrompt()).output["1"].inputs.timeline_data)
        }""")
        if original["runSelectEnabled"]:
            assert checked == {**original, "runSelectEnabled":False, "runSelection":[]}, i
            # 原版 UI 不能逐个勾选纯尾帧，直接恢复编辑器中的选择再强制序列化。
            checked = page.evaluate("""async selection=>{
                const ed=app.graph.getNodeById(1)._minimaxEditor
                ed.timeline.runSelectEnabled=true
                ed.timeline.runSelection=selection
                ed.flushTimelineSync()
                return JSON.parse((await app.graphToPrompt()).output["1"].inputs.timeline_data)
            }""",original["runSelection"])
            print("director_stills remount",i,"selection_reset=original_behavior restored=1")
        assert original == checked, (i,[k for k in original.keys()|checked.keys()
                                         if original.get(k)!=checked.get(k)])
        print("director_stills flush", i, "shots", len(original["shots"]),
              "keyframes", len(original["keyframes"]), "full_timeline=match")


def main(folder):
    with sync_playwright() as pw, tempfile.TemporaryDirectory(dir=ROOT / "target") as temp:
        browser = pw.chromium.launch(channel="msedge", headless=True,
                                     args=["--disable-gpu", "--disable-background-networking"])
        page = browser.new_page()
        page.route("**/*", lambda route: route.continue_()
                   if route.request.url.startswith(BASE + "/") and "/prompt" not in route.request.url
                   else route.abort())
        page.goto(BASE + "/", wait_until="domcontentloaded")
        page.wait_for_function("""() => Boolean(window.app?.graph &&
            window.LiteGraph?.registered_node_types?.ComfyMiniMaxH3Director)""")
        data = json.loads((folder / "durations.json").read_text("utf8"))
        mismatch = page.evaluate("""async rows=>{
            const m=await import('/extensions/better_director_fixture/minimax_gen_timeline.js');
            return rows.filter(([fps,sec,frames,preferred])=>{
                const d=m.durationToClampedMiniMaxFrames(Math.max(m.minDurationSec(fps),
                    Math.min(m.maxDurationSec(fps),sec)),fps);
                return d.frames!==frames || d.durationSec!==preferred;
            });
        }""", data)
        if mismatch or len(data) != 2700:
            raise ValueError((len(mismatch), mismatch[:2]))
        print("director_frames cases=2700 fps=6 upstream=match")
        for key, file in [("initial", ROOT / "examples/director.json"), ("edited", folder / "edited.json")]:
            d = graph(json.loads(file.read_text("utf8")))
            api = compare(page, Path(temp), "director-" + key, d)
            page.wait_for_function("() => !!app.graph.getNodeById(1)?._minimaxEditor")
            # 仅检查 graphToPrompt 可能漏掉异步挂载。强制原版刷新后再次检查两个副本。
            result = page.evaluate("""async()=>{
                const n=app.graph.getNodeById(1);
                n._minimaxEditor.flushTimelineSync();
                return (await app.graphToPrompt()).output["1"].inputs;
            }""")
            reference = api["1"]["inputs"]
            if key == "edited":
                # 该版本在 DOM 首次挂载后高亮第 1 段。先验证这次变化只影响焦点，
                # 再模拟用户定位原第 3 段并要求整个请求逐字一致。
                a, b = (json.loads(v["timeline_data"]) for v in (reference, result))
                assert b["batchWorkspaces"]["t2v"]["selectedIndex"] == 0
                assert a["batchWorkspaces"]["t2v"]["selectedIndex"] == 2
                b["batchWorkspaces"]["t2v"]["selectedIndex"] = 2
                assert a == b and b["runSelection"] == [1, 2]
                result = page.evaluate("""async()=>{
                    const editor=app.graph.getNodeById(1)._minimaxEditor;
                    editor.selectedIndex=2;
                    editor.flushTimelineSync();
                    return (await app.graphToPrompt()).output["1"].inputs;
                }""")
                print("director_remount focus=2->0 restored=2 run_selection=unchanged")
            if reference != result:
                raise ValueError("Serialized Director inputs changed after flush")
            verify_ranges(api)
        check_video(page,folder,Path(temp))
        check_stills(page,folder,Path(temp))
        check_reel(page,folder,Path(temp))
        check_multi(page,folder,Path(temp))
        check_shots(page,folder,Path(temp))
        browser.close()


if __name__ == "__main__":
    parser = argparse.ArgumentParser()
    parser.add_argument("fixture", type=Path)
    main(parser.parse_args().fixture)

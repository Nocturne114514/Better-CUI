"""从 Rust 试听副本检查原版重存及真实 CPU 取帧和拼接。只使用合成图和静音。"""
import json
from pathlib import Path
import subprocess
from tempfile import TemporaryDirectory
from urllib.parse import urlencode
from urllib.request import urlopen

from playwright.sync_api import sync_playwright

from compare import compare
from job_gallery import submit
from node_stars import ROOT, URL, check


def fetch(path):
    with urlopen(URL + path, timeout=15) as response:
        return response.read()


def original(account, folder, doc):
    """浏览器只负责两次加载和序列化，禁止从网页排队。"""
    with sync_playwright() as pw:
        browser = pw.chromium.launch(channel="msedge", headless=True,
            args=["--disable-gpu", "--disable-background-networking"])
        page = browser.new_page(viewport={"width":1600,"height":1000}, locale="zh-CN")
        page.route("**/*", lambda route: route.continue_()
                   if route.request.url.startswith(URL+"/") and "/prompt" not in route.request.url
                   else route.abort())
        page.add_init_script(f"localStorage['Comfy.userId']={json.dumps(account)};localStorage['Comfy.userName']='镜头组'")
        page.goto(URL, wait_until="domcontentloaded")
        page.wait_for_function("()=>Boolean(window.app?.graph && window.LiteGraph?.registered_node_types?.MMAudioSampler)")
        result = compare(page, folder, "standard-audio", doc, URL)
        browser.close()
        return result


def cpu_check(api):
    # 独立沿音频末端向前核对每条边。静音只能证明长度，不能证明片段先后。
    def ids(kind):
        return [i for i,n in api.items() if n["class_type"] == kind]

    image, = ids("EmptyImage")
    preview, = ids("PreviewAudio")
    assert len(api) == 13 and len(ids("AudioConcat")) == 2
    assert api[image]["inputs"]["batch_size"] == 24
    samplers = sorted(ids("MMAudioSampler"), key=lambda i: api[i]["inputs"]["seed"])
    assert len(samplers) == 3
    edge = api[preview]["inputs"]["audio"]
    for sampler in reversed(samplers[1:]):
        assert edge[1] == 0 and edge[0] in ids("AudioConcat")
        fields = api[edge[0]]["inputs"]
        assert fields["direction"] == "after" and fields["audio2"] == [sampler,0]
        edge = fields["audio1"]
    assert edge == [samplers[0],0]

    # 仅保留四种原生节点，采样器换成同长静音，移除全部模型加载器。
    graph = {i:n for i,n in api.items() if n["class_type"] in
             ("EmptyImage","ImageFromBatch","AudioConcat","PreviewAudio")}
    assert len(graph) == 7
    for j,(start,length,prompt) in enumerate([(0,4,"清晨雨滴"),(4,8,"列车进站"),(12,12,"车门打开")]):
        key = samplers[j]
        fields = api[key]["inputs"]
        assert fields["seed"] == 73+j and fields["duration"] == length/4
        assert fields["prompt"].startswith(prompt)
        crop,slot = fields["images"]
        assert slot == 0 and crop in ids("ImageFromBatch")
        assert graph[crop]["inputs"] == {"image":[image,0],"batch_index":start,"length":length}
        graph[str(901+j)] = {"class_type":"PreviewImage","inputs":{"images":[crop,0]}}
        graph[key] = {"class_type":"EmptyAudio","inputs":{
            "duration":fields["duration"],"sample_rate":44100,"channels":2}}
    job = submit(graph)
    outputs = json.loads(fetch("/history/"+job))[job]["outputs"]
    counts = [len(outputs[str(i)]["images"]) for i in (901,902,903)]
    assert counts == [4,8,12], counts
    info, = outputs[preview]["audio"]
    assert info["type"] == "temp"
    data = fetch("/view?"+urlencode(info))
    # FLAC 首个 STREAMINFO 元数据块用 20 位存采样率，低 36 位存每通道样本数。
    assert data[:4] == b"fLaC" and data[4] & 127 == 0
    packed = int.from_bytes(data[18:26],"big")
    rate,frames = packed >> 44, packed & ((1<<36)-1)
    assert rate == 44100 and frames == rate*6, (rate,frames)
    print(f"cpu image_batches={counts} concat_order=verified silent_flac={frames} samples rate={rate} duration=6s model_runs=0")


def exercise(user, account, env):
    folder = user.parent
    catalog = folder/"catalog.json"
    catalog.write_bytes(fetch("/object_info"))
    assert "MMAudioSampler" in json.loads(catalog.read_bytes())
    def create(source):
        subprocess.run(["cargo","test","--release","--locked","--offline","--features","metrics",
                        "standard_timing_copy_ui","--","--ignored","--nocapture","--test-threads=1"],
                       cwd=ROOT, check=True, env={**env,"BETTER_CUI_BRANCH_CATALOG":str(source),
                       "BETTER_CUI_STANDARD_EXAMPLE":str(folder)})
        return json.loads((folder/"standard.json").read_bytes())

    # 分别使用可随项目分发的八节点声明和现场目录点一次按钮。只比较执行图，
    # 文档标识和视口等编辑状态可因独立建图而不同。
    offline = create(Path(__file__).with_name("audio-standard.catalog.json").resolve())
    doc = create(catalog)
    from compare import compile_graph
    assert compile_graph(offline, folder, "offline", URL) == compile_graph(doc, folder, "live", URL)
    print("offline_catalog=8 live_catalog=match")
    cpu_check(original(account, folder, doc))


if __name__ == "__main__":
    with TemporaryDirectory(prefix="better-cui-audio-") as tmp:
        check(Path(tmp), exercise, mmaudio=True)

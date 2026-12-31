"""从隔离 ComfyUI 的实际节点测量局部坐标。只保留槽名、尺寸和布局，不保存控件值。
普通运行逐项核对参考文件。只有显式传入 --write 才更新基线。
"""
import argparse
import json
from pathlib import Path
from playwright.sync_api import sync_playwright
from compare import BASE

TYPES = """EmptyImage SolidMask FeatherMask ImageCompositeMasked PreviewImage ImageScale
ImageScaleBy ImageBatch SplitImageWithAlpha EmptyLatentImage EmptySD3LatentImage
KSampler KSamplerAdvanced CheckpointLoaderSimple VAELoader CLIPLoader UNETLoader
CLIPTextEncode LoraLoader LoraLoaderModelOnly VAEDecode VAEEncode ConditioningCombine
LoadImage SaveImage RandomNoise Reroute
PrimitiveStringMultiline PrimitiveString PrimitiveInt PrimitiveFloat StringConcatenate RegexReplace
ComfyMathExpression PreviewAny ModelSamplingAuraFlow VAEDecodeTiled EmptyFlux2LatentImage
TextEncodeQwenImageEditPlus TextGenerate KSamplerSelect ManualSigmas BasicGuider
SamplerCustomAdvanced ImageFromBatch GetImageSize""".split()

# 高度受限时需保留编辑空间，拉伸时再按文本框数量均分。小数尺寸可捕获提前取整。
STRETCH = """StringConcatenate RegexReplace ComfyMathExpression TextEncodeQwenImageEditPlus
TextGenerate CLIPTextEncode PrimitiveStringMultiline""".split()

# 先执行实际布局和绘制，等 LiteGraph 给 widget 对应的输入端口设置局部位置。
# getConnectionPos 已过时，接线手势与曲线使用的是 getInputPos / getOutputPos。
MEASURE = """types => {
  const g=app.graph, c=app.canvas
  g.clear()
  c.ds.scale=1; c.ds.offset[0]=0; c.ds.offset[1]=0
  return types.map(([type,height])=>{
    const n=LiteGraph.createNode(type)
    if(!n) throw Error(type)
    g.add(n)
    n.pos=[80,100]
    if(height!==null) n.size=[400,height]
    c.setDirty(true,true); c.draw(true,true)
    const local = v=>v.map((x,j)=>Math.round((x-n.pos[j])*1000)/1000)
    const item = {
      type, size:[...n.size].map(x=>Math.round(x*1000)/1000),
      inputs:n.inputs.map((p,i)=>[p.name,!!p.widget,...local(n.getInputPos(i))]),
      outputs:n.outputs.map((p,i)=>[p.name,...local(n.getOutputPos(i))]),
      widgets:(n.widgets||[]).map(w=>w.name)
    }
    if(height!==null) {
      item.requested=height
      item.rows=n.widgets.map(w=>[w.y,w.computedHeight])
    }
    g.remove(n)
    return item
  })
}"""


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("--write", action="store_true")
    args = parser.parse_args()
    with sync_playwright() as pw:
        browser = pw.chromium.launch(channel="msedge", headless=True,
                                     args=["--disable-gpu", "--disable-background-networking"])
        page = browser.new_page(viewport={"width": 1440, "height": 900})
        page.route("**/*", lambda r: r.continue_() if r.request.url.startswith(BASE+"/")
                   and "/prompt" not in r.request.url else r.abort())
        page.goto(BASE+"/", wait_until="domcontentloaded")
        page.wait_for_function("()=>Boolean(window.app?.graph && window.LiteGraph?.registered_node_types?.EmptyImage)")
        cases = [(name, None) for name in TYPES]
        cases.extend((name, height) for name in STRETCH for height in (80, 525.5))
        rows = page.evaluate(MEASURE, cases)
        browser.close()
    path = Path(__file__).with_suffix(".json")
    if args.write:
        path.write_text("[\n" + ",\n".join(json.dumps(r, ensure_ascii=False)
                                            for r in rows) + "\n]\n", "utf8")
    assert rows == json.loads(path.read_text("utf8"))
    print("port_layout_original types=%d nodes=%d inputs=%d outputs=%d submitted=0" %
          (len(TYPES), len(rows), sum(len(r["inputs"]) for r in rows), sum(len(r["outputs"]) for r in rows)))


if __name__ == "__main__":
    main()

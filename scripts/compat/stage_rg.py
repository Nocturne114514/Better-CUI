"""仅准备固定版本的 rgthree Seed。将上游种子控件挂入隔离服务的原生节点，
不加载无关扩展和全局菜单。由对照页显式触发队列事件，页面不接管其他请求。
"""
from hashlib import sha256
from pathlib import Path
from urllib.request import urlopen

TARGET = Path(__file__).resolve().parents[2] / "target"
DEST = TARGET / "comfy-test/custom_nodes/better_rg_fixture"
REV = "27b4f4cdcf3b127c29d5d8135ac1536ecbd4c383"


def read(path, expected):
    local = TARGET / ("rg-" + path.replace("/", "-"))
    if local.is_file():
        data = local.read_bytes()
    else:
        url = f"https://raw.githubusercontent.com/rgthree/rgthree-comfy/{REV}/{path}"
        with urlopen(url, timeout=25) as r:
            data = r.read(1 << 20)
    if sha256(data).hexdigest().upper() != expected:
        raise ValueError(path)
    return data.decode("utf8")


def main():
    if not DEST.parent.is_dir() or DEST.resolve() != DEST:
        raise ValueError("请使用隔离服务")
    py = read("py/seed.py", "FD0CC1857A6EC2D7623C683DC10A70872EB1E3F9EE202D33B0ED5B707C459F22")
    const = read("py/constants.py", "50DEE946013B1D88D01FE9D63C2A7AB4D4C59BE218CF80171F3542B43F0D8558")
    code = const + """
import random
from datetime import datetime

# 拒绝让服务端的随机回退掩盖前端没有解析 -1/-2/-3 的错误。
def log_node_warn(*args, **kwargs):
    raise ValueError("unexpected server-side seed fallback")
""" + py[py.index("initial_random_state ="):] + """
NODE_CLASS_MAPPINGS = {RgthreeSeed.NAME: RgthreeSeed}
WEB_DIRECTORY = "./js"
"""
    compile(code, "rgthree", "exec")
    seed = read("web/comfyui/seed.js", "A9A9DBF92E2A3CE7A867B7DF61F12E4D6BC49F4D41EDDF27E51E62940D874891")
    utils = read("web/comfyui/utils.js", "0BD26067A033689D5B1DFBE6FAEC2855BB2A8947D1031A5060E48ED1415111A7")
    # 使用原始 onNodeCreated、按钮回调、取值和提交逻辑。只替换全局基类和事件路由。
    js = """import {app} from '../../scripts/app.js';
import {ComfyWidgets} from '../../scripts/widgets.js';
class RgthreeBaseServerNode {}
const rgthree = new EventTarget();
""" + utils[utils.index("export function getNodeByIdFromApiPrompt"):
            utils.index("export function findFromNodeForSubgraph")] + seed[
                seed.index("const LAST_SEED_BUTTON_LABEL"):seed.index("RgthreeSeed.title =")] + """
app.registerExtension({
    name:"BetterCUI.IsolatedSeed",
    beforeRegisterNodeDef(cls, data) {
        if(data.name !== 'Seed (rgthree)') return;
        const proto = cls.prototype;
        const create = proto.onNodeCreated;
        for(const name of ['generateRandomSeed','getSeedToUse','handleApiHijacking','handleAction',
                           'addLastSeedValue','removeLastSeedValue']){
            proto[name]=RgthreeSeed.prototype[name];
        }
        proto.onNodeCreated=function(...args){
            const r=create?.apply(this,args);
            this.logger={warnParts:(...args)=>['warn',args]};
            this.properties.randomMin=0;
            this.properties.randomMax=1125899906842624;
            RgthreeSeed.prototype.onNodeCreated.call(this);
            return r;
        }
    }
});
"""
    (DEST / "js").mkdir(exist_ok=True, parents=True)
    for name, body in (("__init__.py", code), ("js/seed.js", js)):
        path = DEST / name
        if path.resolve() != path:
            raise ValueError(path)
        path.write_text(body, "utf8")


if __name__ == "__main__":
    main()

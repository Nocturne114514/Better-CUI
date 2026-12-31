# MOSS 合并预设、图像对比与自动增减输入

在项目目录运行以下命令，第一条打开离线控件示例，第二条打开无需模型的对比图。图像对比需要先连接包含 ImageCompare 和 BatchImagesNode 的 ComfyUI，再按 Ctrl+Enter 获取图像。

```powershell
.\target\release\Better-CUI.exe examples/moss.json
.\target\release\Better-CUI.exe examples/image-compare.json
```

## 画布操作

[合并预设](../examples/moss.json)展示 [MOSS 插件的固定版本](https://github.com/slmonker/ComfyUI-MOSS-Merge-Presets/tree/adaa27eeb827a722573bfc44b259db231d5b5cd2)。可选择 Base-preserve、Balanced、SFT-detail 或 Custom，整体强度可调至 1.25。切回普通预设会收起自定义值，保留已接线的参数。Custom 展开 42 层和 9 个其他参数，取值为 0 到 1。悬停柱形图可检查某层的 SFT 比例，点击 merge_info 查看摘要。

![在 CPU 上绘制的分层权重](moss.png)

图表按节点当前保存的值计算。接线参数在运行时可能取到其他值。摘要按前端规则保留两位小数，执行图导出时刷新旧摘要。未知参数布局回退到通用编辑器。离线示例没有连接任何模型或输出节点，真实合并仍由安装插件的后端负责。

[图像对比](../examples/image-compare.json)将两侧图像分别保存在 CPU 内存中。拖动竖线改变覆盖范围，用左右箭头分别切换批次。仅一侧返回图像时仍可查看该侧。后端按 [ImageCompare 协议](https://github.com/Comfy-Org/ComfyUI/blob/v0.45.0/comfy_extras/nodes_image_compare.py)分别返回 `a_images` 和 `b_images`。执行图的 `compare_view` 使用原版占位值，滑动和翻页无需重新排队。

![合成图像的双侧对比和批次切换](image-compare.png)

[ComfyUI V3 动态输入](https://github.com/Comfy-Org/ComfyUI/blob/v0.45.0/comfy_api/latest/_io.py)支持按前缀编号和按模板命名。连接末尾端口后，在数量上限内补空位。断开中间端口后按顺序压缩并同步后续普通连线与悬空线的槽位。导出保留完整名称，例如 `images.image_0`。离线内置了 TextEncodeMOSSImageEdit 和三类批处理节点的参数，其他节点依赖服务目录。

## 验证范围

[回归记录](moss-test.txt)按测试阶段保留。相同隔离目录上，旧版能编译 1/17 份本机图，新版能编译 2/17 份。新增通过的一份生成 19 个执行节点，合并摘要匹配。其余 14 份缺少合计 43 种必需节点，另 1 份没有输出。只在内存中检查这些文件，没有向服务提交。

- 4 种模式分别通过上游 Python 合并函数检查 51 项系数。用记录器接收 add_patches 调用，未加载正式模型。图像对比检查 A/B 数量为 1+2、0+2 和 1+0 的情况。
- 7 组合成图与原版前端及其重存结果一致。5 组主动替换过期摘要，覆盖 Base-preserve 的零强度和满强度。另两组检查图像对比以及删除首个输入再接线，端口数量按 3 → 2 → 3 变化。
- 2160 × 1350 原生窗口各测 12 秒，图像对比 P95 为 7.07 ms，权重图为 2.87 ms。共 8,034 次进程采样，本地和非本地显存峰值均为 0 B。另有[合成权重推理验证](inference.md)。这些采样不包含桌面合成器和 Python 服务，也不能保证所有驱动和工作流下的长期表现。

## 复现

准备好[隔离服务](compatibility.md)后运行以下命令。准备脚本校验固定版本 Python、前端脚本和许可证的 SHA-256，在项目测试目录附加模型记录器。重启隔离服务时在白名单中追加 `better_moss_fixture`。

```powershell
.\target\test-venv\Scripts\python.exe -X utf8 scripts/compat/stage_moss.py
```

另开终端运行。Rust 测试产生浏览器对照需要的四份合成文件。完整验证脚本可在其他测试选项基础上开启 `-Moss`。

```powershell
$env:BETTER_CUI_TEST_SERVER = 'http://127.0.0.1:18189'
cargo test --release --locked -- moss_ compare_canvas_split --include-ignored --test-threads=1 --nocapture
cargo build --release --locked
.\target\test-venv\Scripts\python.exe -X utf8 scripts/compat/moss.py
cargo run --release --locked --features metrics -- --compare-smoke --server http://127.0.0.1:18189 --probe
cargo run --release --locked --features metrics -- examples/moss.json --probe
cargo build --release --locked
```

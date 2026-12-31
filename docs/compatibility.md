# 插件与工作流兼容性复测

另见[完整 VideoHelperSuite 与动态格式测试](vhs.md)。该测试在下述隔离环境中额外启用真实插件和 Web 扩展。

## 测试范围

本轮使用独立 ComfyUI v0.45.0、前端包 1.58.5、Windows x64、CPU 版 PyTorch。仓库中的[测试准备脚本](../scripts/compat/stage.py)按固定提交和文件摘要取得十三个 Python 源文件，提取八个节点所需的类、辅助函数、触发词查询和 [LoRA 标签搜索及推荐权重](lora-online.md)相关方法。其余依赖由[测试环境](../scripts/compat/fixture.py.in)提供。测试副本只监听本机 18189 端口。正式前端仍然连接用户指定的 ComfyUI 服务。

| 节点 | 已检验的行为 | 边界 |
| --- | --- | --- |
| [Easy Use 的 promptList](https://github.com/yolain/ComfyUI-Easy-Use/blob/f552f400d00bd4d5f9b87fde72ec5759a7626a10/py/nodes/prompt.py) 和 [ShowText](https://github.com/pythongosssss/ComfyUI-Custom-Scripts/blob/609f3afaa74b2f88ef9ce8d939626065e3247469/py/show_text.py) | 五个输入、列表串联、十行结果顺序、第五个输入的点击命中、显示缓存 | 未加载插件的浏览器脚本 |
| [LoRA 加载器](https://github.com/willmiao/ComfyUI-Lora-Manager/blob/6d3f82976fd140499bcb000a3c078dbd31d98898/py/nodes/lora_loader.py) | 读取新旧控件布局、保留扩展字段、切换启用、撤销、负权重、列表和标签双向更新 | 用隔离目录中的秩一权重检验[模型库检索](models.md)。未覆盖真实扩散模型、CLIP 推理、自动补全或特殊量化模型 |
| [LoRA 栈](lora-stack.md) | 追加到 Stacker、按编号合并、动态端口、跨图同步和 API 恢复 | 原版合并器回调与 Python 上游执行，使用测试索引。动态运行时列表不做静态替换 |
| [触发词](https://github.com/willmiao/ComfyUI-Lora-Manager/blob/6d3f82976fd140499bcb000a3c078dbd31d98898/py/nodes/trigger_word_toggle.py) | 隐藏字段、数组包装、按强度序列化和禁用项过滤 | 已覆盖同图和[跨子图同步](models.md#跨子图同步触发词)，测试使用合成索引 |
| [TextToList](https://github.com/MeeeyoAI/ComfyUI_StringOps/blob/d683188ef829c14be8f1a05385345583bd82ee50/meyo_node_String.py) 和 [CR Text Input Switch](https://github.com/Suzie1/ComfyUI_Comfyroll_CustomNodes/blob/d78b780ae43fcf8c6b7c6505e6ffb4584281ceca/nodes/nodes_utils_logic.py) | 按分隔符拆分、排除空项、选择第二个输入、批量传到文本输出 | 本机 TextToList 没有插件版本标记，按输入和输出结构选择对应实现，尚未确认用户服务安装的具体版本 |

LoRA 控件协议依据插件的[版本标记与控件 ID](https://github.com/willmiao/ComfyUI-Lora-Manager/blob/6d3f82976fd140499bcb000a3c078dbd31d98898/vue-widgets/src/main.ts)和[标签解析](https://github.com/willmiao/ComfyUI-Lora-Manager/blob/6d3f82976fd140499bcb000a3c078dbd31d98898/web/comfyui/utils.js)。API 列表常量使用 `__value__`，连线仍为源节点 ID 和端口号，参见 [ComfyUI 执行参数处理](https://github.com/Comfy-Org/ComfyUI/blob/v0.45.0/execution.py)。附带的适配器图只能连接测试节点。它使用一维线性层和秩一补丁，基础权重、输入值和两个低秩因子都是 1。开启时预期结果为 1 加模型强度，关闭时为 1。

![校准 LoRA、模型输出和触发词](lora.png)

## 对照方法

[自动对照脚本](../scripts/compat/compare.py)用独立的无头 Edge 实例加载本机原版前端。阻止访问外部网页。默认打开仓库内七个示例。添加 `--edits` 后还会在浏览器里独立执行子图转换并核对[五份子图文件](subgraph.md)、[接口编辑](ports.md)、[分线点路径与编号](routes.md)、[原生模型和本地化标题](models.md)以及[画布内文本编辑](text.md)。浏览器不排队。取原版导出执行图后按 JSON 保存语义去掉 undefined 字段，再在原版重开，并分别用 Rust 编译初始工作流与重存工作流。三个结果必须与原版第一次导出的整个执行图相等，忽略 JSON 对象键顺序。任一步失败即返回非零退出码。

- 渐变、四图、视频、提示词、子图、分线和[子图迁移](route-transfer.md)示例共 50 个执行节点，均通过。包含子图边界的提升参数、旁路、种子、嵌套编码参数。浏览器重存时未连线的控件插槽会被省略，子图需要用边界名称配合 `widgets_values_named` 恢复。在构造具名宽度与位置数组冲突的样本时，原版使用位置数组值。
- 在本机 17 份工作流中，隔离环境能编译其中一份包含 TextToList 的工作流。另用它的脱敏副本进行上述对照，替换了标题、路径、提示词等控件内容并简化了扩展元数据。18 个执行节点均匹配。曾发现 ModelSamplingAuraFlow 省略了旧文件中没有的可选参数，已按节点声明恢复尾部默认值。原文件没有被覆盖或提交，私有样本不随仓库分发。
- 运行脚本加载的是插件子集，只有提供相应 Python 节点时才能验证执行。LoRA Manager 的完整 JavaScript、索引器和浏览器界面没有参加对照。测试未验证全部插件的界面一致性。

## 完整 CPU 回归环境

本机已按各模块说明准备 19 个测试节点目录和[颜色匹配依赖](batch-io.md)时，可用[启动脚本](../scripts/serve-compat.ps1)统一设置白名单和 Python 模块路径。脚本不安装依赖，退出时恢复当前终端的环境变量。只复测下方基础示例时用基础服务即可。两种服务共用 18189 端口。

```powershell
.\scripts\serve-compat.ps1 -CheckOnly
.\scripts\serve-compat.ps1
```

另开 PowerShell 执行完整测试，其中包括上传、排队和撤销合成任务。仅针对隔离服务。原版浏览器升级脚本需要当前发行版、Edge 和 Playwright。

```powershell
.\scripts\verify.ps1 -TestServer http://127.0.0.1:18189 -Moss -SaveNodes -Assist -Board -RgSeed -H3 -LoopVideo -Impact -VideoSR -BatchIO -Priority -Controls -Compat -Kj -Vhs -PaintBrowser
.\target\test-venv\Scripts\python.exe -B -X utf8 scripts/compat/upgrades.py
```

## 复现

以下命令从项目根目录执行。准备独立的 ComfyUI 测试副本 `target/comfy-test` 与装好依赖的 Python 环境 `target/test-venv`。准备脚本只改动 target 中的测试目录，首次使用会下载并校验上游源文件。不要将测试节点放入日常服务。测试中会向隔离服务上传合成文件和提交任务。

```powershell
python -X utf8 scripts/compat/stage.py
.\target\test-venv\Scripts\python.exe -s target/comfy-test/main.py --cpu --listen 127.0.0.1 --port 18189 --disable-all-custom-nodes --whitelist-custom-nodes better_cui_fixture --disable-auto-launch
```

另一个 PowerShell 中运行以下命令。浏览器对照需要在测试环境中安装 Playwright，实测版本 1.66.1，使用本机 Edge。去掉 `-Compat` 可在普通隔离服务上跳过专用测试节点。

```powershell
.\scripts\verify.ps1 -TestServer http://127.0.0.1:18189 -Compat
.\target\test-venv\Scripts\python.exe -X utf8 scripts/compat/compare.py --edits
```

加入 `-PaintBrowser` 可在专用服务上运行[原版遮罩编辑器双向测试](paint.md)，会额外上传合成图的四份分层文件。加入 `-WorkflowDir` 可只读审核本地工作流目录。加入 `-Measure` 可复测预览、模型库和插件画布，`-Stress` 另测 100 至 5,000 节点的合成图。[大图对照记录](viewport.md)包含原版浏览器相机轨迹和交互回放。下表为单独测量的三张画布，均在本地载入工作流并连续平移、缩放，未同时运行模型或打开浏览器。

| 场景 | 采样数 | 窗口帧率 | P95 帧间隔 | 前端本地 / 非本地峰值 |
| --- | ---: | ---: | ---: | ---: |
| 提示词列表 | 528 | 44.0 fps | 27.00 ms | 0 / 0 B |
| LoRA 参数 | 632 | 52.7 fps | 21.27 ms | 0 / 0 B |
| 子图实例 | 667 | 55.5 fps | 20.47 ms | 0 / 0 B |

[原始输出摘录](compat-test.txt)包含测试名称、前向结果、浏览器对照、目录审核汇总、帧间隔及 DXGI 采样。计量不包含桌面合成器、推理进程或两帧之间的临时分配。


# KJNodes 多输入与缩放

[三色批量工作流](../examples/multi.json)只需 KJNodes 与内置节点。[文本工作流](../examples/multi-text.json)还需要提供 ShowText 的 ComfyUI-Custom-Scripts。两个示例都可以离线编辑，运行时请连接安装了相应插件的 ComfyUI。

![三种输入颜色按顺序通过批处理和缩放节点](kj.png)

## 编辑方法

1. 点击 `inputcount` 修改数量。此时输入值已经改变，端口仍保持原状。
2. 点击节点底部或属性面板的「更新输入端口」。新增的插槽可以像普通输入一样接线。缩减数量会移除多余插槽和相关连线。
3. 用 **Ctrl+Z** 撤销端口变化。再撤销一次可以恢复前一次独立的数量编辑。打开原版重存的文件时，缺少控件插槽的节点仍可显示更新按钮。

按钮只负责更改图的结构。执行时插件根据 `inputcount` 读取实际输入。数量和已连接端口不一致可能造成后端省略输入或执行失败。若将外部整数连到 `inputcount`，本地更新按钮仍采用控件内的值。

## 覆盖范围

测试以本机实际节点记录的 [KJNodes 版本](https://github.com/kijai/ComfyUI-KJNodes/tree/57105374f47d0fbb49c9c3926fb981702e0a4b5c)为基准。隔离服务提取 10 个节点类和必要的依赖，原版浏览器载入同版本的动态输入回调。Rust 前端独立绘制及处理端口，运行时不执行插件的 JavaScript。

| 测试节点 | 三路与两路样例的检查 |
| --- | --- |
| JoinStringMulti、JoinStrings | 中文字符串顺序、分隔符、再次拼接后的文本 |
| ImageBatchMulti、ImageResizeKJv2 | 三张及两张 48×32 预览、输入顺序和首像素颜色 |
| MaskBatchMulti | 转为图像后的批量数量、黑色和中灰首像素 |
| ImageAddMulti | 叠加后的蓝通道 |
| CrossFadeImagesMulti、TransitionImagesMulti | 两帧过渡分别返回 7 帧和 4 帧，首尾颜色与对应输入一致 |
| ImageConcatMulti | 水平拼接到 288×64 和 192×64，另测首个输入切换输出类型 |
| ConditioningMultiCombine | 使用内置 LotusConditioning 固定条件，后端返回的输入数量分别为 3 和 2 |

固定版本的 CrossFadeImagesMulti 默认过渡帧数为 1。实际执行在上游 `frame / (transitioning_frames - 1)` 处抛出 ZeroDivisionError。Rust 保留新建默认值和原文件设置，在属性和参数窗口提示。表中转场任务显式设置为 2 帧。ImageResizeKJv2 的 keep_proportion 元数据默认值为布尔 false，原版新建时选择第一项 stretch，Rust 新建行为与之相同。未测试该节点的 NVIDIA 视频超分分支。

[测试记录](kj-test.txt)包含合成工作流执行结果和原版浏览器对照。先在原版创建节点、调用插件按钮，再比较端口名、类型与默认控件，经原版从三路缩减到两路后核对边数和执行图。对 Rust 创建的数据和原版重存数据各编译一次，完整比较包括 `_meta` 和 `Update inputs` 的 null 占位。

本机工作流中的两个 JoinStringMulti 节点只在内存副本测试。新增一个空端口再移除，单独排除节点高度的变化后，完整 JSON 值相同。部分文件缺失输出反向引用，更新时在临时副本上修复索引以验证边表，保留用户文件及其他节点的原始数据。测试没有执行本机工作流或加载用户模型。

## 原生窗口采样

每个画布在 2160×1350 的窗口中平移、缩放 12.01 秒。图像样例在第六个节点使用本地 alpha-check.png 预览，截图则来自隔离后端真实返回的三张纯色图片。显存数据仅代表前端进程在硬件适配器节点 0 的逐帧采样，不包含系统合成器、模型进程和采样之间的瞬时变化。

| 合成图 | 样本数 | 平均帧率 | P95 帧间隔 | 本地峰值 | 非本地峰值 |
| --- | ---: | ---: | ---: | ---: | ---: |
| 批量图像及本地预览 | 1,113 | 92.7 fps | 13.83 ms | 0 B | 0 B |
| 字符串拼接 | 1,466 | 122.1 fps | 11.45 ms | 0 B | 0 B |

## Prompt Assistant 的离线检查

本机有一份工作流同时使用 JoinStrings 和 PromptExpand。隔离后端没有加载语言模型插件。[目录生成脚本](../scripts/compat/expand_schema.py)只从[对应的固定版本](https://github.com/yawiii/ComfyUI-Prompt-Assistant/blob/e0587e6d50939ae05e92922f1ed2fce008c7f622/node/expand_node.py)读取 define_schema 方法，通过 ComfyUI 的 V3 接口生成目录记录。脚本对预设、服务选项使用空配置，不导入原插件的执行方法，不读取服务密钥。这里只能检查字段、必填项、控件顺序和连接关系，无法验证用户的规则名、服务名或语言模型输出。

加载 KJNodes 后的隔离目录中共有 1,116 种类型，能编译 1/17 份工作流。缺失的类型从 61 种减至 58 种，其中 47 种位于启用路径。

加入 PromptExpand 声明的本地副本可编译 2/17 份工作流，还有 14 份存在缺失的启用类型、1 份缺少可执行输出。任何配置都未向服务端发送本机工作流。复现时在项目根目录、隔离服务运行期间执行以下命令。

```powershell
Invoke-WebRequest http://127.0.0.1:18189/object_info -OutFile target/kj-catalog.json
.\target\test-venv\Scripts\python.exe -X utf8 scripts/compat/expand_schema.py
.\target\release\Better-CUI.exe --audit 'D:\ComfyUI\user\default\workflows' --check --catalog target/expand-check.json
```

## 复测

先按[插件隔离环境](vhs.md)准备测试副本及依赖。以下命令只在测试目录中使用，启动前确保测试端口空闲。

```powershell
.\target\test-venv\Scripts\python.exe -X utf8 scripts/compat/stage_kj.py
.\target\test-venv\Scripts\python.exe -s target/comfy-test/main.py --cpu --listen 127.0.0.1 --port 18189 --disable-all-custom-nodes --whitelist-custom-nodes better_cui_fixture ComfyUI-VideoHelperSuite better_kj_fixture --disable-auto-launch
```

在另一窗口执行。测试脚本会提交合成任务并写入隔离后端临时目录。原版浏览器对照依赖上一条测试生成的文件。

```powershell
.\scripts\verify.ps1 -TestServer http://127.0.0.1:18189 -Compat -Kj -Vhs -PaintBrowser -WorkflowDir .\examples
.\target\test-venv\Scripts\python.exe -X utf8 scripts/compat/kj.py
cargo run --release --locked --features metrics -- examples/multi.json --preview examples/alpha-check.png --probe
cargo run --release --locked --features metrics -- examples/multi-text.json --probe
cargo build --release --locked
```

若要在本地内存副本上复测多输入端口，将 `BETTER_CUI_TEXT_WORKFLOWS` 临时设为本机工作流目录，然后运行 `cargo test --release --locked kj_local_slot_roundtrip -- --nocapture`。此测试不会把路径、文本或实际工作流写进测试样例。

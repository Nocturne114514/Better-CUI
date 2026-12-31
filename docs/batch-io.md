# 批量读图、标签保存和调色

![文件输入与输出路径来自上游，未编号时画布提示同名覆盖](batch-text.png)

## 编辑批量工作流

打开[读图与写入示例](../examples/batch-text.json)。在程序中载入画布不会自动运行。示例按项目隔离服务的目录组织，实际使用前请核对相对于 **ComfyUI 服务进程** 的路径。使用其他主机时，路径指向服务器上的文件。

- 路径、前缀等已接线的行显示来源编号，单击可定位上游，属性面板也有同一链接。可追溯同层分线点、旁路和命名引线。直接字符串常量会显示内容，动态文件名只显示来源，不尝试读取远程目录。切换到子图定义时，共享实例的传入值可能不同，因此无法确定来源时保留「来自上游」。
- WAS 的单张模式从索引 0 开始。顺序模式按标签保存计数，到最后一张会回到第一张。随机模式由种子和有序文件列表决定。切换模式时输入和现有连线都保留。
- 文本拼接按输入端口顺序忽略空文本，实际换行与 `\n` 均可作为换行分隔符。写入前通过预览节点检查文字。**编号位数为 0 时同名文件会被覆盖**。要保留历次结果，请改成正数，并使用独立输出路径。编号递增、时间模板和写入权限由 WAS 后端处理。
- 图像标签节点的模型文件和配置文件接入普通字符串节点时，也可以直接定位来源。刷新目录后优先采用后端实际枚举。
- 断开服务器仍可查看和编辑本次核对过的控件布局。离线元数据不参与提交，客户端不执行 Python 插件。

## 颜色匹配和放大

![画布上的两张合成输入图、MKL 调色和放大显示的结果](color-match.png)

[调色示例](../examples/color-match.json)从隔离输入目录中读取两张合成图，第一张作为目标，第二张作为参考。可切换方法、强度和多线程选项。客户端只解码并在 CPU 上绘制后端返回的图像。调色方法名中的 GPU 描述的是后端能力。此处的测试服务使用 CPU 版 PyTorch。

[放大测试图](../examples/sesqui-test.json)使用测试专用输出 BCUI_LatentProbe。普通后端请替换为工作流所需的潜空间消费者。上游原始权重仅测试 SDXL 和 Flux2，均使用合成空潜空间，验证权重加载、输入格式、张量尺寸和数值一致性。尚未验证带有用户模型与实际内容的整条生成链。

## 测试范围

[测试记录](batch-io-test.txt)区分执行图、真实运行和前端指标。浏览器将同一组合成画布重存后与 Rust 的提交参数比较。调色与放大再通过原版图独立执行，比较解码后的 RGB 字节和张量摘要。浏览器不提交写文件的图。Rust 测试只向隔离目录写入合成数据。

- [WAS Node Suite 3.0.1](https://api.comfy.org/nodes/was-ns/versions/3.0.1) 使用原版读图、计数、拼接、编号、编码和写文件逻辑。测试替换了持久化数据库、历史和路径权限入口，限制输入输出范围。
- [KJNodes](https://github.com/kijai/ComfyUI-KJNodes/blob/ab72eda7ffad6280422d71ab7d54d3fb87c0ba18/nodes/image_nodes.py#L151) 运行上游 ColorMatchV2。CPU 下的 MKL、直方图、Lab 三种方法分别核对。MKL 上游转换实数张量时有丢弃虚部警告，结果以实际输出的 8 位 RGB 为准。
- [SesquiLSR](https://github.com/LoganBooker/SesquiLSR/tree/821e6db7412089f2a5c0a106c42d3c1a396b9515) 使用同一提交的原版网络、适配器和两个 safetensors 检查点，权重查询限制在隔离目录。未加载用户目录里的模型。
- [Easy Use 1.3.5](https://api.comfy.org/nodes/comfyui-easy-use/versions/1.3.5) 和 [LayerStyle 2.0.40](https://api.comfy.org/nodes/comfyui_layerstyle/versions/2.0.40) 的清理节点只用原版声明检查控件和执行图。隔离服务禁止执行这两个清理操作。普通后端运行时仍使用其安装的插件。

## 复现

在[隔离服务环境](compatibility.md)中准备需要的依赖和固定版本。准备脚本核对上游摘要，写入项目 target 目录。启动 18189 服务时保留原测试白名单并添加 `better_batch_fixture`，确保下面的 PYTHONPATH 用于该服务。

```powershell
uv pip install --no-cache --no-deps --target target/batch-python --python target/test-venv/Scripts/python.exe color-matcher==0.6.0
python -B -X utf8 scripts/compat/stage_batch.py
$env:PYTHONPATH = (Resolve-Path target/batch-python).Path
```

在项目根目录按顺序运行。完整验证脚本可追加 `-BatchIO`，此选项包含需要隔离服务的 Rust 测试。浏览器对照会重置该隔离服务的执行缓存，避免复用此前的输出。不要与其他测试共用队列。

```powershell
$env:BETTER_CUI_TEST_SERVER = 'http://127.0.0.1:18189'
cargo test --release --locked batch_io_ -- --include-ignored --test-threads=1 --nocapture
cargo build --release --locked
.\target\test-venv\Scripts\python.exe -B -X utf8 scripts/compat/batch_io.py
cargo run --release --locked --features metrics -- --files-smoke --server http://127.0.0.1:18189 --probe
cargo run --release --locked --features metrics -- --color-smoke --server http://127.0.0.1:18189 --probe
cargo build --release --locked
```

# RIFE 插帧和 ReCaVSR 视频放大

## 画布操作

打开 [RIFE 示例](../examples/rife.json)，连接装有对应节点和权重的后端。示例将两张 256×160 的纯色图组成一批。将 multiplier 设为 4 时，在首尾两帧之间插入三帧。点预览可按顺序查看全部五帧。没有指定跳帧规则时，输出帧数是「输入帧数减一，乘以倍率，再加一」。插帧只产生图像序列，要保存视频还需要把输出接到创建视频节点。

![RIFE 四倍插帧得到五个按顺序排列的预览](rife.png)

[ReCaVSR 示例](../examples/recavsr.json)展示视频输入、帧率接线与保存。模型库新增「ReCaVSR 视频放大」，选择后端 recavsr 目录里的主模型。示例中的 transformer.safetensors 是示意文件名，请按服务实际目录调整。prompt.safetensors 和 flashdecoder.safetensors 是配套文件，放在主模型所在的同一目录。运行示例会在后端保存视频。

![经过模型加载、帧率提取和放大的视频接线示例](recavsr.png)

- 视频和图像序列只连接一种。传入视频时沿用原帧率和音轨，fps 只对图像序列有效。选择 vae 解码需要连接 Wan 2.2 VAE。
- 节点底部和属性栏提示未接输出、冲突接线、配套文件误选、RIFE 4.26 忽略 ensemble 等情况。提示不会改变参数和连线。kv_offload 和编码器影响模型后端，Rust 画布不创建 GPU 设备。
- 离线控件只识别已核对的字段数量和类型，后端声明优先。新建节点先放普通端口再放控件端口。打开旧图不改动端口编号。遇到无可用权重的空下拉框，新建加载器保留原版的空值。

## 验证边界

[测试记录](video-sr-test.txt)覆盖三种新建节点的 24 个输入端口、19 个控件及其默认值。用原版浏览器加载和重存两种放大输入以及两种插帧倍率，四组执行图均与 Rust 一致。RIFE 使用 [固定版本的插帧实现](https://github.com/Fannovel16/ComfyUI-Frame-Interpolation/blob/26545cc2dd95bc3d27f056016300673bdeee78f5/vfi_models/rife/__init__.py)和 [4.9 权重](https://github.com/Fannovel16/ComfyUI-Frame-Interpolation/releases/tag/models)。隔离服务只允许本地已校验的该版本权重，禁用自动下载，使用只读权重加载方式。两种倍率共 8 帧，逐像素比较了 327,680 个 RGB 像素。测试范围限于 CPU 后端、float32、batch_size 2，不代表其他精度或硬件的推理质量。

[ReCaVSR 上游实现](https://github.com/PedroMarinhoDev/ComfyUI-ReCaVSR/blob/831769467c89b35ee47926189ac8189be63883d1/nodes.py)在没有 Triton 时没有定义另一个模块导入的 tl。隔离副本在这个分支将 tl 设为空，保留原版控件和执行方法。实际没有装载放大权重或运行放大推理。参考实现见[上游注意力模块](https://github.com/PedroMarinhoDev/ComfyUI-ReCaVSR/blob/831769467c89b35ee47926189ac8189be63883d1/recavsr/attention.py)。

本机工作流只读。含这三类节点的文件中，RIFE 的输出未接到保存路径。只核对了 19 个具名控件与 3 个已接线的放大输入，未提交该工作流。扩充隔离服务的节点目录后，旧版和新版均可编译 10/17，先前目录为 9/17。编译通过不保证文件、模型和输出路径可用。

在 2160×1350 的原生窗口中，每个场景平移缩放约 12 秒。放大示例、本机视频工作流和插帧预览的 P95 帧间隔分别为 4.29、4.02 和 4.60 毫秒，10,817 次前端进程显存采样的本地和非本地峰值均为 0 B。本机工作流 SHA-256 前后一致。独立 CUDA 另测合成扩散模型的预览，未用于这三个场景。采样不包含桌面合成进程、后端或采样间隙的瞬时占用。

## 复测方法

在[隔离测试环境](compatibility.md)中运行准备脚本，按固定摘要下载插件代码和一个 RIFE 检查点到项目 target 目录。保留已有测试白名单，另加 `better_reca_fixture` 和 `better_rife_fixture`，重新启动 18189 服务。

```powershell
python -B -X utf8 scripts/compat/stage_video_sr.py
```

服务就绪后按顺序运行。也可以在常规验证脚本中加 `-VideoSR` 运行 Rust 回归。浏览器对照会清空隔离服务的执行缓存并重新提交 RIFE 合成图。需要先运行 Rust 测试生成新建节点和 RGB 基准。

```powershell
$env:BETTER_CUI_TEST_SERVER = 'http://127.0.0.1:18189'
cargo test --release --locked video_sr_ -- --include-ignored --test-threads=1 --nocapture
cargo build --release --locked
.\target\test-venv\Scripts\python.exe -B -X utf8 scripts/compat/video_sr.py
cargo run --release --locked --features metrics -- --rife-smoke --server http://127.0.0.1:18189 --probe
cargo run --release --locked --features metrics -- examples/recavsr.json --probe
cargo build --release --locked
```

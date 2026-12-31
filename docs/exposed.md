# 在父画布查看子图预览

![同一个子图节点在父画布上显示反相和镜像两路结果](exposed.png)

打开[双路预览示例](../examples/exposed.json)，连接已运行的 ComfyUI 后按 Ctrl+Enter。这个示例使用两张纯色图、羽化遮罩和两种图像变换，无需模型。子图的两幅预览分别显示反相和镜像结果。点击任意一幅进入原图查看器，双击实例标题仍然进入子图内部。

## 显示和隐藏

- 单击实例，打开「属性 → 子图预览」。勾选要显示的图像来源，Ctrl+Z 撤销、Ctrl+Y 重做。设置保存在当前实例。若该实例位于共享定义内部，对定义的改动仍会影响所有使用此定义的地方。
- 按 Ctrl+Shift+G 打包时，自动加入 KSampler、KSamplerAdvanced、PreviewImage、SaveImage、GLSLShader 以及内层已公开的画布图像来源。是否有图取决于后端实际发送的帧。隐藏某项只改变显示，仍会执行工作流中启用的节点。
- 采样预览需后端开启相应选项，例如 `--preview-method latent2rgb`。显示空间不足时自动扩展画布上的矩形，不改动保存的节点尺寸。多个来源分区显示。单张图点击进入查看器，批量图点击后先在[节点内展开](batch-grid.md)，再点图像可进入查看器。
- 每份子图实例使用自己的执行路径，例如 `10:6` 与 `11:6`。相同定义中同号节点不会跨实例混用图像。父画布与子图共用同一个 CPU 图像缓存，清理前端缓存会同时移除两处显示。
- 已保存的空列表保持为空。嵌套预览按名称逐层查找，最多 24 层。循环、缺失来源和无效路径不会猜测成别的实例。要隐藏仍被上层引用的来源，先在外层实例中取消它。[底栏选择实例](instances.md)和双击父图实例标题都能显示该实例的预览。「仅编辑定义」不显示实例结果。
- 仅支持原版 `$$canvas-image-preview` 画布来源。第三方 DOM 预览控件、独立音频控件及自定义脚本未接入。

## 离线检查

指定本地图片与目标执行路径可检查预览区域，无需连接或执行工作流。以下命令将示例中的第一路替换为本地预览，当前文档不会写入这张图片。

```powershell
.\target\release\Better-CUI.exe examples/exposed.json --inspect 10 --preview docs/gradient.png --preview-at 10:6
```

## 验证

![父图中的采样预览与最终解码结果](exposed-cuda.png)

截图中的随机噪点来自小型合成测试模型。上方为采样预览，下方为最终解码结果，右侧显示独立测试后端返回的设备报告。此案例校验图像传输和呈现，不评价生成质量。

[验证记录](exposed-test.txt)包含独立打包对照、点击批次、真实文件只读检查、窗口回放与显存采样。使用[项目隔离环境](compatibility.md)在端口 18189 运行 CPU 服务后，可以复查双图与嵌套图。

```powershell
cargo build --release --locked
$env:BETTER_CUI_TEST_SERVER = 'http://127.0.0.1:18189'
cargo test --release --locked exposed_ -- --nocapture
.\target\test-venv\Scripts\python.exe -B -X utf8 scripts/compat/exposures.py
```

在[独立 CUDA 推理环境](inference.md)的 18190 端口上，以下命令把固定合成图的采样、解码和预览三个节点打包，检查父图中实际提交的采样帧及最终图像。仅使用项目自带的隔离测试图。

```powershell
cargo run --release --locked --features metrics -- --inference-probe cuda-subgraph
$env:BETTER_CUI_INFERENCE_DEVICE = 'cuda-subgraph'
cargo test --release --locked tiny_live_inference_roundtrip -- --ignored --nocapture
cargo build --release --locked
.\target\test-venv\Scripts\python.exe -B -X utf8 scripts/compat/inference.py cuda-subgraph
```


# rgthree 种子和 SDXL 推理验证

打开 [两节点示例](../examples/rgseed.json)，连接装有 rgthree 的 ComfyUI，选择运行次数并按 Ctrl+Enter。右侧节点显示本次实际使用的种子。未连接时也能编辑和保存。

![种子按钮和文本输出](rgseed.png)

- 每次随机填入 `-1`。生成固定随机值会立即替换输入框的数字。使用上次值会复制最近一次成功入队的数字。
- 属性面板可选递增 `-2` 或递减 `-3`。第一次没有记录时先取随机值。上次值按当前文档的图和节点记录，重开文件或切换服务会清空。
- 点击运行时，发送给后端的执行图和工作流副本使用同一具体数值。编辑器保留指令，离线导出 API 也保留指令。外接种子由上游控制。多个实例复用同一子图定义时共享该定义中的一个种子。
- 随机范围读取节点属性，含下限、不含上限。无效范围会阻止提交。超出种子范围的递增或递减回退为随机。未实现插件完整右键菜单、自定义布局及所有版本的按钮。

## 对照方法

使用[固定版本的 Seed 源码](https://github.com/rgthree/rgthree-comfy/blob/27b4f4cdcf3b127c29d5d8135ac1536ecbd4c383/src_web/comfyui/seed.ts)。[准备脚本](../scripts/compat/stage_rg.py)核对上游代码摘要，只装载种子节点，用隔离的注册和事件入口运行原始按钮及入队逻辑。后端收到特殊值会报错，防止服务端回退掩盖前端缺陷。

在项目测试环境执行 `python scripts/compat/stage_rg.py`，给 18189 的隔离服务白名单加上 `better_rg_fixture`。启用 `scripts/verify.ps1` 的 `-RgSeed` 并指定 `-TestServer http://127.0.0.1:18189`。另用带 Playwright 的测试 Python 运行 `scripts/compat/rgseed.py`。测试把随机范围缩到 [41, 42)，六次提交前对照得到 41、42、43、42、99、41。Rust 窗口逻辑另向测试后端连续排队三次，末次 PreviewAny 显示 43。真实文件仅检查内存副本和窗口。

## 实测结果

在独立 CUDA 服务上，两次加载相同的 SDXL 检查点，分别由 Rust 和原版前端构造请求。Rust 窗口显示 8/8 张实时预览及最终图，2,099 次 DXGI 进程采样中，本地和非本地显存峰值都为 **0 B**。原版独立重跑的 196,608 个 RGB 像素全部相同。首次冷启动后端耗时 302.97 秒，超过旧测试窗口的 300 秒上限，未计通过。放宽测试时限后复测使用已预热的文件缓存。详见[测量记录](rgseed-test.txt)。

| 场景 | 进程采样数 | 本地 / 非本地峰值 | 结果 |
| --- | ---: | ---: | --- |
| 本机工作流，只打开主图 | 3,576 | 0 / 0 B | 文件哈希不变 |
| 合成扩散模型，CUDA | 2,596 | 0 / 0 B | 8 张预览均呈现，49,152 像素一致 |
| SDXL，CUDA | 2,099 | 0 / 0 B | 8 张预览均呈现，196,608 像素一致 |

共 8,271 次进程采样。SDXL 复测时窗口为 2160×1350，12 秒内平均 174.9 fps，帧耗时 P95 为 8.25 毫秒。两次后端执行分别用时 7.87 秒和 6.82 秒。两个请求都实际执行了 8 次 U-Net 前向和 1 次 VAE 解码，输出张量都在 CUDA。后端钩子观测到的最大 PyTorch 分配量为 5,219,016,704 字节。本机低显存配置下 CLIP 文本编码在 CPU。实际收到的 PNG 中，工作流和执行图的种子、模型名以及采样器的种子连线均符合预期。

本组结果只覆盖一种模型、固定种子、分辨率和后端配置。冷启动超时后将独立诊断上限调整至 900 秒。后续[嵌套图慢盘复测](progress.md)记录到更长的加载时间，诊断上限已调整至 2,400 秒。DXGI 测量不包括帧间瞬态、桌面合成器或后端占用。浏览器对照用的是隔离注册的种子节点，未运行完整 rgthree 插件包，也未向后端提交用户的 17 份工作流。

## 从慢盘顺序读取一次

权重保存在 USB 磁盘、项目在本地 SSD 时，可选择[隔离加载脚本](../scripts/compat/checkpoint_local.py)。使用下面「在隔离后端复测 SDXL」的 CUDA 包、测试虚拟环境和三组测试节点，跳过手工启动服务的步骤。关闭项目测试服务，确认 18189 和 18190 均空闲。以下脚本要求 Windows、PowerShell 7 和 Python 3.12，且项目 target 目录可用空间至少为权重大小加 3 GiB。

```powershell
$python = './target/test-venv/Scripts/python.exe'
$cuda = Join-Path ([System.IO.Path]::GetTempPath()) 'Better-CUI-gpu-2.11-cu130'
& $python -B -s -X utf8 scripts/compat/checkpoint_tests.py -v
& $python -B -s -X utf8 scripts/compat/checkpoint_local.py 'G:/example/model.safetensors' --cuda $cuda
```

脚本只读指定的一个 safetensors 文件，用 4 MiB 块顺序复制到 target 下的临时目录，边复制边算 SHA-256，再读取副本核对摘要。临时文件名固定，不把原始文件名写入工作流。后端仅注册测试节点，使用独立用户目录、临时目录、输出目录和内存数据库。节点结果缓存关闭，两次请求都执行采样和解码。脚本调用现有的双层子图测试，再核对原始 PNG 内嵌的工作流和执行图。比较时只忽略后端新增的节点顶层 is_changed 指纹。

正常退出或脚本抛出异常时会终止本次服务并移除临时目录。强制结束进程或断电可能留下 checkpoint-local- 前缀的临时文件夹。测试生成的 target/checkpoint-subgraph-workflow.json 和 target/checkpoint-subgraph-result.png 供复核，用完可清理。已有结果会阻止下一次运行。不要将副本的读盘时间与已预热的推理时间合并为前端帧耗时。

## 在隔离后端复测 SDXL

本项需要本机已有的 SDXL 单文件权重，包含两个文本编码器、扩散网络和 VAE。使用 [GPU 测试环境](inference.md)的 CUDA 依赖及测试 Python。先关闭 18189 测试服务，两个服务共用测试临时目录。把权重所在目录以 ComfyUI 的 extra model paths 配置挂入隔离服务的 checkpoints 类别。配置文件和结果放在 target 下，不提交文件名或路径。

```powershell
$python = '.\target\test-venv\Scripts\python.exe'
& $python scripts/compat/stage_rg.py
foreach ($id in 'gpu','checkpoint') {
    $dir = "target/comfy-test/custom_nodes/better_${id}_fixture"
    New-Item -ItemType Directory -Force -Path $dir | Out-Null
    Copy-Item -LiteralPath "scripts/compat/${id}_fixture.py" -Destination "$dir/__init__.py"
}
& $python -s target/comfy-test/main.py --listen 127.0.0.1 --port 18190 `
    --disable-all-custom-nodes --whitelist-custom-nodes better_gpu_fixture better_checkpoint_fixture better_rg_fixture `
    --cache-none --extra-model-paths-config target/rg-models.yaml --lowvram --reserve-vram 1.0 `
    --disable-pinned-memory --preview-method latent2rgb --disable-auto-launch `
    --disable-dynamic-vram --disable-cuda-malloc --disable-async-offload
```

例如临时的 `target/rg-models.yaml` 可以写成下面这样，把示意目录换成只含测试权重的路径。

```yaml
test_sdxl:
    base_path: D:/example/checkpoints/
    checkpoints: .
```

另开 PowerShell，设置 `$env:BETTER_CUI_TEST_CHECKPOINT = 'example.safetensors'` 为目录中实际文件名，执行 `.\scripts\inference.ps1 -Device checkpoint`。运行前确认目标文件 `target/checkpoint-result.png` 不存在。该文件含工作流和模型名，对照完毕后可清理。测试不会写入原始权重或用户工作流。

[内置图](../scripts/compat/checkpoint.json)固定种子 12345，512×384，Euler，normal，8 步，CFG 5，使用陶瓷茶壶静物提示词。两次运行都禁用中间结果缓存。第一次从原生窗口提交，要求接收 8 条带归属信息的实时预览，提交至少 2 帧不同预览和最终图。第二次加载浏览器原版前端，比较原始和重存文件的执行图，再独立提交原版生成的请求。比较解码后的全部 RGB 像素。测试节点只记录 U-Net 和 VAE 解码器的输出设备、调用次数及 PyTorch 当时的已分配字节数。该数值不含全部驱动和缓存开销。



也可以在同一隔离环境运行 `.\scripts\inference.ps1 -Device checkpoint-subgraph`，把采样器放到第二层子图，解码和最终预览留在第一层。详见[执行进度与预览对照](progress.md)。

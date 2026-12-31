# 保存图片、文件名与执行通知

![合成图的 CPU 预览和窗口内通知](save.png)

## 使用

打开 [保存示例](../examples/save.json)。没有后端时也能编辑保存格式和文件名。连接已安装 [LoRA Manager](https://github.com/willmiao/ComfyUI-Lora-Manager/blob/6d3f82976fd140499bcb000a3c078dbd31d98898/py/nodes/save_image.py) 和 [Custom Scripts](https://github.com/pythongosssss/ComfyUI-Custom-Scripts/blob/609f3afaa74b2f88ef9ce8d939626065e3247469/py/system_notification.py) 的服务后，Ctrl+Enter 会将渐变图写入该服务输出目录的 Better-CUI 子目录。示例不需要模型。

1. 在保存节点选 PNG、JPEG 或 WebP。按[插件的格式切换规则](https://github.com/willmiao/ComfyUI-Lora-Manager/blob/6d3f82976fd140499bcb000a3c078dbd31d98898/web/comfyui/save_image_extra_output.js)显示 WebP 压缩方法或 JPEG 色度抽样。切换格式仍保留其他值。专用控件有接线时保留可见端口。
2. 文件名前缀支持 `%date:yyyy-MM-dd%`、`%date:hh-mm-ss%` 和 `%节点名.控件名%`。提交或导出执行图时按桌面本地时间展开。节点优先匹配属性 `Node name for S&R`，再匹配标题，重名时使用首个。插入值中的文件名非法字符替换为下划线。未知标记、`%batch_num%`、`%width%` 等保留给后端。核心保存节点与 VHS_VideoCombine 也会展开。直接打开或保存画布不会把日期写死。
3. 打开 `embed_workflow` 后，PNG 或 WebP 可拖回窗口或用 Ctrl+O 恢复节点。图库导出会保留原文件字节。JPEG 在该插件中没有这种工作流回读能力。WebP 只检查 RIFF 中的 EXIF 字段，支持上游核心和 LoRA Manager 的两种前缀。程序只将工作流另存为 JSON。
4. 通知节点支持每次执行提示和仅队列清空时提示。后者在任务结束后查询后端剩余任务数，查询失败时跳过。通知在窗口中保留 8 秒，Windows x64 也会请求系统通知，受系统勿扰设置影响。执行事件和历史回执按任务及节点去重。浏览已完成的历史不会重复提醒。测试入口不向系统桌面发送合成通知。

## 验证边界

[回归摘要](save-test.txt)包含前后两个版本在相同隔离节点目录下的审计。增加保存、通知及 [ComfyLiterals](https://github.com/M1kep/ComfyLiterals/blob/bdddb08ca82d90d75d97b1d437a652e0284a32ac/nodes.py) 后，旧程序与新程序都可编译 4/17 份工作流。相较上阶段增加的两份来自测试环境的节点覆盖。编译成功只能说明执行图可以生成。Rust 保存行为的变化另用原版重存对照和真实输出文件检验。

- 浏览器在隔离环境中加载原版保存脚本，按 3 种格式核对控件显隐。另比较两种保存节点按标题和别名引用其他节点的执行图。全部使用合成图。
- 保存节点运行上游图像编码、批次命名与嵌入工作流逻辑。元数据采集器返回空值，不加载实际 LoRA 索引，也不测试配方入库。检查两个 PNG 的批次顺序、三种格式的尺寸和原始字节导出后能否恢复对应画布。未向后端提交用户图。
- 通知使用上游 Python 回执，Rust 同时识别列表和标量。原版插件在当前隔离服务上会产生 IS_CHANGED 缺少 self 的警告。通知功能的测试不依赖该方法，未实测 Windows 通知中心的最终展示。

[原生窗口采样](save-test.txt)在 2160 × 1350 分辨率下持续 12 秒，包含静态 WebP 输出、格式参数、执行通知和平移缩放。共 2,299 次前端进程采样，本地和非本地显存峰值均为 0 B，P95 帧间隔为 7.21 ms。没有测量 Windows 通知中心和系统合成器。

## 复现

在[现有测试环境](compatibility.md)中执行。准备脚本只写项目内的独立服务，按 SHA-256 校验各插件的固定源码。重启 18189 的 CPU 服务时，在原有白名单中加入 `better_save_fixture` 和[队列测试节点](../scripts/compat/queue_fixture.py)所在的 `better_queue_fixture`。

```powershell
uv pip install --no-cache --python target/test-venv/Scripts/python.exe piexif==1.1.3
.\target\test-venv\Scripts\python.exe -B -X utf8 scripts/compat/stage_save.py
```

在第二个终端运行。完整回归也可在已有参数上添加 `-SaveNodes -Priority`。合成图的保存位置为测试服务的 `output/Better-CUI`。

```powershell
$env:BETTER_CUI_TEST_SERVER = 'http://127.0.0.1:18189'
cargo test --release --locked save_ -- --include-ignored --test-threads=1 --nocapture
cargo build --release --locked
.\target\test-venv\Scripts\python.exe -B -X utf8 scripts/compat/save.py
cargo run --release --locked --features metrics -- --save-smoke --server http://127.0.0.1:18189 --probe
cargo build --release --locked
```

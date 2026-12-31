# 超分控件、种子和缓存

[控件示例](../examples/controls.json)使用纯色图和一个固定种子，不读取本机工作流。双击节点打开属性，或点击画布的值。运行整个示例需要后端提供 RTX 和 Easy Use。仅查看与编辑不依赖这两个插件。

## 超分控件

[RTX 0.1.3 发布包](https://cdn.comfy.org/comfyui/comfyui_nvidia_rtx_nodes/0.1.3/node.zip)与[新版声明](https://github.com/Comfy-Org/ComfyUI_Nvidia_VFX_Nodes/blob/38d790ded00650681fa3645362efe28c8560cf40/__init__.py)有不同的控件数量。识别到的旧版数组支持离线编辑。联网后优先使用实际服务声明，新版补充的强度和图像编码只在有明确默认值时显示。只打开文件不会补写缺失字段。离线遇到未知选项或额外尾部值时保留通用编辑方式。

切换倍数与目标尺寸时，按键名保留质量、更新具名字段并清掉失效的子参数。节点会扩大可见区，原文件中的尺寸保持原样。仍在使用的端口同步更新普通连线与悬空线。若要移除的参数仍有接线，程序会拒绝切换，用户可以先断开它。一次撤销同时恢复分支、值与连线。

## 手动种子

[Easy Use 的种子节点](https://github.com/yolain/ComfyUI-Easy-Use/blob/b0b47ca1372117fce575d9e744655344ebff6bef/py/nodes/seed.py)与[前端按钮](https://github.com/yolain/ComfyUI-Easy-Use/blob/b0b47ca1372117fce575d9e744655344ebff6bef/web_version/v2/assets/extensions-fYtSdVkC.js)分属两端。手动按钮生成小于 2⁵⁰ 的非负整数，策略改为 fixed。序列化保留按钮的 null 占位，执行图仅提交 seed。种子由上游连接提供时不显示按钮。

- 显示「随机固定种子」时只编辑，支持撤销。离线控件不会改变缺失插件报告。
- 显示「随机种子并运行一次」时会提交整个工作流一次。按钮不会修改工具栏的批次数。提交失败仍可撤销种子编辑。撤销编辑不会取消已提交的任务。
- 「文件 → 清理预览缓存…」在空闲时可用。清理前请导出需要保留的预览。该操作会释放媒体和侧栏缩略图，保留文本输出、模型列表和工作流历史。后端模型和队列不受影响。

## 复测

按 [KJNodes 环境说明](kj.md)准备测试服务和插件，在启动前再运行以下命令。安装脚本对下载的文件核验 SHA-256。隔离环境提取两版 Easy Use 相同的种子类，RTX 仅加载两版参数声明，共用四档质量选项。第二版采用测试别名。隔离节点会主动拒绝超分推理。

```powershell
.\target\test-venv\Scripts\python.exe -X utf8 scripts/compat/stage_controls.py
.\target\test-venv\Scripts\python.exe -s target/comfy-test/main.py --cpu --listen 127.0.0.1 --port 18189 --disable-all-custom-nodes --whitelist-custom-nodes better_cui_fixture ComfyUI-VideoHelperSuite better_kj_fixture better_seed_fixture better_rtx_schema --disable-auto-launch
```

另开一个 PowerShell 窗口。在隔离服务上提交合成种子到 PreviewAny，浏览器只对比执行图。可将 BETTER_CUI_TEXT_WORKFLOWS 设为本地工作流目录，额外验证内存副本，原文件不会提交或改写。

```powershell
.\scripts\verify.ps1 -TestServer http://127.0.0.1:18189 -Controls -Compat -Kj -Vhs -PaintBrowser
.\target\test-venv\Scripts\python.exe -X utf8 scripts/compat/controls.py
cargo run --release --locked --features metrics -- examples/controls.json --probe
cargo build --release --locked
```

[测试记录](controls-test.txt)包含实际工作流只读统计、两版超分声明各两种模式的原版对照，以及前端进程的显存采样。RTX SDK 推理和用户实际模型的输出质量不在本项测试范围。

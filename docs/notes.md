# 在画布上读写便签

打开[便签示例](../examples/notes.json)。左侧为 Markdown 说明，中间是检查清单和纯文本备注。右侧的色样只用标准节点。连接 ComfyUI 后按 Ctrl+Enter 会生成 768×512 的纯色图，无需模型。

![CPU 排版的 Markdown 说明、任务清单、普通便签和后端色样](notes.png)

## 使用方法

- 右击画布空白处选「添加便签」或「添加 Markdown 便签」。这两项离线可用。搜索「便签」也能找到。
- 在便签正文上单击进入源文本编辑，按 Esc 结束。编辑时保留 Markdown 标记。离开编辑后按 Ctrl+Z 撤销一次输入。便签没有输入或输出端口，不会进入执行图。与其他节点一样，正文仍会随完整工作流元数据保存和提交。
- 在有滚动条的正文内滚动可继续阅读。将指针移到节点外再滚动即可缩放画布。缩得太小或正文未完整露出时，可通过节点属性编辑。
- 普通便签原样显示文字。Markdown 支持标题、加粗、斜体、删除线、引用、列表、代码、分隔线和表格。任务清单只读，修改源文本里的 `[ ]` 和 `[x]` 即可更新标记。
- 选中网页链接会显示规范化的目标地址，可以复制、取消或用浏览器打开。只有确认打开才会把地址交给系统浏览器。只接受带主机名、不含登录信息的 HTTP 和 HTTPS 地址。

## 实测与限制

[原始测试记录](notes-test.txt)包含常规回归、原版重开、窗口和软件帧缓冲对照。

| 检查 | 结果 |
| --- | --- |
| 本机只读 | 17 份工作流内 23 张普通便签、12 张 Markdown 便签，共 19,549 个字符。按原尺寸分别绘制并滚动到底部，20 张需要滚动。没有保存或上传原文 |
| 原版前端 1.58.5 | 两份合成工作流共 5 张便签，重开后文字一致、虚拟节点标记正确，原文件与原版重存文件生成的执行图均一致 |
| 隔离后端 | 仅执行 EmptyImage 和 PreviewImage，所有 393,216 个像素均为 `#316594`。画布截图内识别到 80,351 个目标颜色像素 |
| 窗口 | 2160×1350 连续平移和缩放 12 秒，1,779 次提交，平均 148.2 fps，帧间隔 P95 为 10.68 ms。DXGI 本地与非本地显存峰值均为 0 B |
| 局部重绘 | 28 张本机画布的 644 帧与完整重绘逐像素一致 |

本次显存读数覆盖 Rust 前端进程，使用测试后端返回的色样做预览。未计入外部浏览器、桌面合成和 Python 服务。浏览器对照检验文字、结构标签和执行图，未验证两者的字体、换行与间距逐像素相同。

Markdown 按 CPU 排版规则显示，表格采用等宽列。嵌入图片只保留替代文字，HTML 不执行，换行标签会按换行处理。单张便签预览上限为 64 KiB 源文本和 8,192 个解析事件。超限时显示提示，打开编辑和保存仍使用完整原文。

## 复测

在项目根目录按[隔离环境说明](compatibility.md)启动测试服务。第一条命令会提交合成图，并生成原版对照所需的文件。只复测便签无需安装其它第三方节点。

```powershell
$env:BETTER_CUI_TEST_SERVER = 'http://127.0.0.1:18189'
cargo test --release --locked notes_ -- --include-ignored --nocapture --test-threads=1
cargo build --release --locked
.\target\test-venv\Scripts\python.exe -X utf8 scripts/compat/notes.py
cargo run --release --locked --features metrics -- examples/notes.json --preview target/notes-result.png --probe
cargo build --release --locked
```

设置 `BETTER_CUI_TEXT_WORKFLOWS` 指向工作流目录可额外检查本机便签。该项只在内存中定位和绘制，不输出文件名或正文。设置 `BETTER_CUI_WORKFLOW_TRACE` 后运行 `cargo test --release --locked --features metrics retained_workflow_window_trace -- --test-threads=1 --nocapture` 可复查局部重绘。

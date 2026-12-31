# 固定、折叠、禁用与旁路

[节点状态示例](../examples/states.json)只需要标准 ComfyUI 后端，无需模型。打开后按 Ctrl+Enter，主预览会出现蓝绿色渐变。金色图钉表示位置已固定，紫色「旁路」跳过反相，粉色「禁用」让第二个预览不参与本次执行。

![第一轮仅显示主预览](state-before.png)

选中「反相」按 Ctrl+B 恢复节点。再选中「对照预览」按 Ctrl+M，按 Ctrl+Enter 重跑。主预览显示反相图，对照预览显示原图的水平镜像。

![第二轮同时显示反相和镜像](state-after.png)

## 选择与操作

| 操作 | 行为 |
| --- | --- |
| P | 逐项切换固定。固定节点仍能编辑参数与连线，不能拖动、改尺寸或折叠。选中分组标题按 P 只切换分组本身 |
| Alt+C | 逐项切换折叠，跳过固定节点。折叠操作按所选实例的路径影响共享定义。选中同一子图的两个实例时，内部节点翻转两次，显示状态保持不变 |
| 点标题圆点 | 只改变当前节点的折叠状态，保留子图内部布局 |
| Ctrl+M | 将选中节点禁用。已全部禁用时再按恢复正常 |
| Ctrl+B | 将选中节点旁路。已全部旁路时再按恢复正常。连接仍需满足类型要求 |
| Ctrl+Z / Ctrl+Y | 一次撤销或重做整组选区的变化。拖动固定节点不会清空重做记录 |

右键菜单提供同样的四个状态操作。显式[对齐、分布和微移](layout.md)会移动已选的固定节点，保留固定标记。[混合选区](clipboard.md#同时选择节点和分组)的模式和折叠命令作用于直接选中的节点，以及中心点落在任一选中组内的节点。重复命中的节点只处理一次。复杂嵌套和交叠情况下的所有快捷键组合仍未逐项对照。按 P 固定整个组与逐个固定节点的作用不同，固定分组后仍可以移动组内未固定的节点。

## 折叠标题和接线

原版按 12 像素 Inter 测量标题，再加两端各 30 个逻辑像素，宽度最多等于展开宽度。折叠不会改变保存的尺寸。折叠后的输入线从标题左边中点进入，输出线从右边中点引出。要从具体端口拉出新线，先展开节点。以「创建遮罩」为例，标题宽度为 108，原先展开的 230 宽区域不再全部拦截鼠标。

- 左、上边界属于标题，右、下边界属于外部。在空白背景上从出线点中心起拖会平移画布，往里一格起拖才移动节点。
- 已核对 15 个合成标题的尺寸和两端坐标。原版与 Rust 各回放 5 次节点移动、3 次平移和 1 次展开接线。Rust 另外验证了撤销。
- 本机 32 个折叠节点按 Rust 当前显示名，用断网空白页和原版字体复测，宽度最大差值为 0。这项对照只验证给定标题的度量，不验证缺失插件的运行时标题。字形绘制仍使用 Rust 字体。未覆盖的字形按全角估算，复杂文字连写及多码位表情可能产生偏差。

运行中的前端只读取内置的[字宽和字距](../src/canvas/fold_metrics.json)。用隔离服务启动原版后执行以下命令复核。原版脚本仅在加上 --write 时更新基线。[实测日志](fold-layout-test.txt)包含可执行文件和参考数据的 SHA-256。

~~~powershell
.\target\test-venv\Scripts\python.exe -B -s -X utf8 scripts/compat/fold_layout.py
cargo test --release --locked --offline --features metrics fold_layout
~~~

若已在本机设置 BETTER_CUI_TEXT_WORKFLOWS 和 BETTER_CUI_PORT_CATALOG，分别指向工作流目录和离线节点目录 JSON，可另外执行以下命令。该项使用本机验证环境中的字体和 Edge。日志不写入标题、原始文件名或控件内容。

~~~powershell
$env:BETTER_CUI_FOLD_PYTHON = (Resolve-Path '.\target\test-venv\Scripts\python.exe').Path
cargo test --release --locked --offline --features metrics fold_layout_local -- --ignored --nocapture
~~~

## 验收范围

- Windows 原生窗口实际提交 2,574 帧。2160×1350 下连续平移与缩放 12 秒，平均 214.5 fps，帧间隔 P95 为 6.64 ms。每帧分别读取当前进程的 DXGI 本地与非本地显存，两个峰值均为 0 B。窗口加载的是本次隔离服务返回的主预览。测试期间不重复排队，计算范围与[推理实测](inference.md)一致。该帧率仅代表这张九节点合成图。
- 在同一份 768×512 输出上逐像素比较。恢复反相后，各通道与 255 减原值的差至多为 1。恢复对照预览后，393,216 个像素与原图的水平镜像完全一致。另在两张界面截图内检查文字和主预览的实际颜色，防止将收到图片但未绘制的情况判为成功。
- 17 份本机文件含 28 张画布，495 个节点中有 24 个固定、32 个折叠、138 个旁路。逐图切换四种选区命令，撤销后文档与原始 JSON 值相同。644 帧局部重绘与完整重绘的像素一致。没有执行这些工作流。
- [实测日志](states-test.txt)中原版键盘、命令重开、执行图、窗口和局部重绘各自独立验证。没有使用截图相似度代替执行结果比较。

## 复测

在项目根目录使用[隔离服务](compatibility.md)和本机 Edge。所有排队任务都来自合成示例。原版对照需要上一条命令生成的文件，地址固定为 127.0.0.1 的 18189 端口。

```powershell
.\scripts\verify.ps1 -TestServer http://127.0.0.1:18189 -Compat
.\target\test-venv\Scripts\python.exe -X utf8 scripts/compat/states.py
cargo run --release --locked --features metrics -- examples/states.json --preview target/state-result.png --probe
cargo build --release --locked
```

[原版对照脚本](../scripts/compat/states.py)将键盘焦点置于浏览器画布，依次验证六次按键。再对混合选区及子图运行 12 次原版命令，读取 Rust 端逐步保存的文件，并在原版重开。按图和节点 ID 比较固定、折叠、执行模式，忽略未设置和显式为 false 的差别。额外将两个共享实例同时选中，对照外层和内部节点的最终状态。两份可执行示例另外比较完整执行图，包括原版保存后再读的结果。

设置环境变量 `BETTER_CUI_TEXT_WORKFLOWS` 后运行 `cargo test --release --locked state_controls_local_graphs -- --nocapture` 可在本机工作流的内存副本上复测。该检查不上传工作流，不保存副本，日志仅输出汇总数量。

要单独比较局部重绘与完整重绘，可在本次 PowerShell 会话中把 `BETTER_CUI_WORKFLOW_TRACE` 指向本机工作流目录，然后执行以下命令。

```powershell
cargo test --release --locked --features metrics retained_workflow_window_trace -- --test-threads=1 --nocapture
```

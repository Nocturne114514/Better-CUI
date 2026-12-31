# 节点端口与控件位置

打开[重叠分线示例](../examples/stacked-reroutes.json)，在画布上从「前景色」输出拖到交点圆心，或从「独立预览」反向拖回交点。按 Ctrl+Z 撤销。切换曲线、折线和直角线时，端点和拖动的起始位置都来自同一份节点布局。

![端口、控件、分线点和悬空线的 CPU 渲染结果](port-layout.png)

## 位置规则

[布局实现](../src/canvas/slots.rs)以节点正文左上角为原点。普通输入向右 10 个画布单位，输出距右侧 9 个单位。首行中心向下 14 个单位，后续行间隔 20。指定了有效局部坐标的插槽使用该位置，不占用自动排列的行号。折叠节点保留标题边缘的接线方式。无效局部坐标回退到自动排列。

标准控件与普通数据口分别计数。例如两种 KSampler 的模型、正负条件和潜空间输入占四行。第一项控件的连接点在正文顶端下方 96 个单位，后续控件每行 24 个单位。种子的生成策略占一行，不单独增加端口。节点内容过短时，界面为最后一个控件留出空间，文件中的原始尺寸保留。定制节点的多行编辑器、触发词和时间线仍按各自的行高布局。

## 多行文本与动态控件

打开[文本处理示例](../examples/text-layout.json)，连接原版 ComfyUI 后按 Ctrl+Enter。示例只使用内置节点，无需模型。右侧应显示「雨后，渔火亮起。 / 海面上，渔火的倒影随波荡漾。」。将「替换为」改成「星光」再运行，可以看到两处替换结果一起变化。

![四节点示例的实际 CPU 渲染画面和后端文本结果](text-layout.png)

- 直接点「文本 B」「正则表达式」或「替换为」输入文字。接线后上游输入优先，断开连线可继续编辑本地草稿。正则和数学表达式禁用提示词权重快捷键。
- 拖高文本拼接或正则替换节点时，单行控件保留 24 个画布单位，多行文本框均分剩余高度，每个最少 50 个单位。端口位于各自控件顶部下方 10 个单位。最小高度下按原倍率可直接编辑，缩小或遮挡后可使用参数窗。
- TextGenerate 的新格式可能先保存采样子参数的端口，再保存采样模式的端口，控件值则先存模式。离线缺少具名副本时，只有端口完整、子参数连续、模式值也吻合才调整读取顺序。载入不重写文件。
- 对比了 56 个实际展开节点上的 61 个多行文本框和 88 个已保存的控件端口。检查的是离线与读取目录两条路径中各自的文字框及端口对应关系。新版目录可能增加字段，不要求不同版本间的节点高度相同。

## 原版对照

在隔离的 ComfyUI v0.45.0、前端 1.58.5 中运行[测量脚本](../scripts/compat/port_layout.py)。脚本通过原版 LiteGraph 新建节点并绘制，读取实际输入、输出位置。保存的[参考数据](../scripts/compat/port_layout.json)含端口和控件名称、节点尺寸和端口坐标，不含提示词和模型参数。Rust 只用参考文件中的结构重建节点，独立计算坐标。

- 46 种节点共 60 组尺寸，235 个输入和 77 个输出在离线识别、读取隔离服务目录和本机快照时均通过。7 种文本节点额外检查高度 80 和 525.5 时的实际尺寸和逐行位置，包含原版自动补足最小高度的情形。[文本布局复测记录](text-layout-test.txt)另测显式局部位置、错误数值和折叠端口。测试覆盖标准画布，未覆盖所有插件自绘控件或 Vue 节点。
- [曲线测试](../src/route_view.rs)从工作流的实际 Rust 布局取得端点。三份图共 27 段曲线与 54 条折线路径在 55%、100%、150% 缩放下通过，另核对折线 519 次分段拾取。悬停路径用原版文字宽度和矩形作为输入，六组场景中的 48 段缩放曲线最大控制点偏差为 0.000061 个逻辑像素。字体和整图外观仍需分别对照。
- [触摸回放](reroute-branches.md#触摸重叠线头)直接使用各自布局中的端口。30 组平移的最大单轴差从 2.999969 降至 0.000031 个逻辑像素。测试容差收紧到 0.01，75 组触摸的连线拓扑均与原版一致。
- 本机 17 份工作流、28 张画布、541 条连线只在内存中检查。隐藏连线后共得到 541 对标签，27 张有连线的画布另测插入分线点和回显。原件未修改，也未向后端排队。详见[测试记录](port-layout-test.txt)。

## 复测

在仓库根目录运行。原版对照和带目录的复测需启动本机 18189 的[隔离服务](compatibility.md)。脚本默认只校验数据。仅在确认需要更换参考版本时才传入 `--write`。

```powershell
cargo test --release --locked --offline --features metrics port_layout -- stacked_curves_match_browser badge_reveal_browser_geometry link_badges_browser_layout --nocapture --test-threads=1
.\target\test-venv\Scripts\python.exe -B -X utf8 scripts\compat\port_layout.py
$qa = 'G:\Cache\Better-CUI\port-layout-qa'
New-Item -ItemType Directory -Force -Path $qa | Out-Null
$env:BETTER_CUI_PORT_CATALOG = "$qa\catalog.json"
Invoke-WebRequest -Uri 'http://127.0.0.1:18189/object_info' -OutFile $env:BETTER_CUI_PORT_CATALOG
cargo test --release --locked --offline --features metrics port_layout_catalog -- --ignored --nocapture --test-threads=1
Remove-Item Env:BETTER_CUI_PORT_CATALOG
$env:BETTER_CUI_TEST_SERVER = 'http://127.0.0.1:18189'
cargo test --release --locked --offline --features metrics text_layout_backend -- --ignored --nocapture
Remove-Item Env:BETTER_CUI_TEST_SERVER
```

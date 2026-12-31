# 边界框布局

![Rust 放大编辑页与灯塔、帆船和海报标题的三个区域](boxes.png)

打开[海报布局示例](../examples/boxes.json)。离线可以画框和编辑布局。连接具备 CreateBoundingBoxes、Flux3LayoutPrompt 和 PreviewAny 的 ComfyUI 后，按 Ctrl+Enter 可以检查生成的布局文本，无需模型。这个示例只输出文字和布局表。

## 在节点里画框

![节点内的边界框和两条连线](boxes-node.png)

- 从点阵空白处拖动以新建矩形。拖动内部移动区域，拖动边或角可缩放。默认按网格吸附，按住 Shift 可暂停吸附。松开鼠标才更新文档，一次拖动可以用 Ctrl+Z 撤销。
- 点击点阵或已有框打开大图，也可以选中节点，在「属性」中点「编辑边界框…」。移动整个节点请拖动标题栏。Alt 拖动节点沿用画布复制操作。
- 网格以图像像素为单位，每个方向的间隔取 32 与该轴长度除以 64 后向上取整的较大值。缩放画布不改变存储的坐标。框的任一边小于画幅对应边的 0.5% 或不足一个像素时，忽略此次拖动，已有框仍保留。删除请进入放大页。

## 在放大页精调

1. 选中编号或区域。重叠时可按住 Alt 点击切换，也可以用右侧列表。用 X、Y、宽、高设置像素位置和尺寸，或在画布上拖动边角。
2. 选择「物体区域」填写描述。选择「文字区域」还可以单独填写画面文字。点击色块改色，右键移除。「+ 颜色」最多添加到五种。
3. 上移和下移会调整布局表顺序。提示词里已有的 `<obj_1>` 等引用不会自动改写，调整顺序后请核对。Delete 或 Backspace 删除选中区域，文本输入期间按键留给输入框。
4. 「撤销」「重做」只处理当前草稿。「应用到节点」合并为一次文档修改，回到画布后按 Ctrl+Z 可整体撤销。选择「返回画布」可以放弃草稿。编辑页不自动保存或排队。

## 数据和范围

框位置按左上角的像素 x、y 与像素 width、height 保存。类型、画面文字、描述和调色板位于 metadata。原版核心节点执行时转换为千分比坐标，顺序是上、左、下、右。未修改的附加字段、上次上游输入 last_incoming 以及节点连线保持原值。编辑器检查最多 2048 个框，宽高最大 16384 像素，不能识别的框拒绝写回。

宽高或编辑状态由连线提供时，禁止写入本地框。文字在右侧属性栏编辑，尚未支持双击框内原位改字。

## 连接上游背景和边界框

![同一个布局编辑页显示执行返回的渐变背景和三个区域](boxes-input.png)

打开[带输入的示例](../examples/boxes-input.json)，连接支持上述节点的 ComfyUI，按 Ctrl+Enter。示例用基础图像节点生成渐变，节点 7 提供三个框。运行完成后点击节点 6 中的画布即可在背景上拖动。节点 9 显示布局提示词，节点 10 单独显示结果图。示例无需模型。

- 收到图片后，宽高分别取最接近的 16 像素倍数，最小为 16。已有框随宽高等比或分轴缩放。新传入的框已使用图像像素坐标，不再缩放一次。
- 布局输入与上次相同时保留手动调整。改变节点 7 的框后再次运行，新的非空布局会取代当前布局。自动修改可以用 Ctrl+Z 撤销。需要保留修改时请保存工作流，程序不会改写已提交的历史记录。
- 历史恢复也会尝试载入背景。后端清理临时图片后可能需要重新运行。每个标签最多保留八张长边不超过 1024 像素的 CPU 缩略图。清理媒体会释放背景，已写入文档的布局仍可编辑。
- 同一子图定义有多个实例时按实例显示背景，不自动覆盖共享布局。排队期间若目标字段、连线或直接上游参数发生变化，或者正在绘制或编辑框，会跳过布局写回。如需更新请完成编辑后重新运行。

## 复测

在项目目录按[隔离服务说明](compatibility.md)启动测试后端，再在另一个 PowerShell 窗口运行下列命令。浏览器脚本只使用本机合成示例，对照原版 Vue 画布的实际指针事件和重新导出的执行参数。本地布局和上游输入的队列测试分别提交两次和三次合成示例。背景探针每次调用另提交一次固定示例，只接受带项目标记的隔离服务。

~~~powershell
$env:BETTER_CUI_TEST_SERVER='http://127.0.0.1:18189'
cargo build --release --locked
.\target\test-venv\Scripts\python.exe -B -X utf8 scripts/compat/boxes.py
.\target\test-venv\Scripts\python.exe -B -X utf8 scripts/compat/boxes_input.py
cargo test --release --locked --features metrics box_layout -- --include-ignored --test-threads=1 --nocapture
cargo test --release --locked --features metrics box_source -- --include-ignored --test-threads=1 --nocapture
cargo run --release --locked --features metrics -- --box-source-probe --hidden
cargo run --release --locked --features metrics -- examples/boxes.json --inspect 1 --boxes --probe --hidden
cargo build --release --locked
.\target\release\Better-CUI.exe examples/boxes.json --inspect 1 --boxes
~~~

[本地布局测量](boxes-test.txt) · [背景和输入测量](boxes-input-test.txt) · [输入同步](../src/boxes/sources.rs) · [背景对照](../scripts/compat/boxes_input.py) · [坐标与绘制](../src/boxes.rs) · [编辑页](../src/app/box_editor.rs) · [原版对照](../scripts/compat/boxes.py)

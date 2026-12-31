# 从 API JSON 恢复画布

先点击「连接后端」或使用「文件 → 打开离线节点目录…」。按 Ctrl+O 选择 [API 渐变样例](../examples/api/gradient.json)，或把文件拖进窗口。确认右侧有预览节点，要运行时连接后端并按 Ctrl+Enter。打开、粘贴和转换文件都不会自动运行。

![从六个 API 节点生成的可编辑画布](api-import.png)

## 选择打开还是粘贴

- **打开文件**会创建一个未保存的新标签。可以移动节点、修改参数、接线和撤销。Ctrl+S 会询问新的画布路径。保存为普通工作流后才能保留这次编辑的布局。
- **粘贴到画布**时，先从「文件 → [导出 API 格式](api-draft.md)…」复制 API JSON，或从文本编辑器复制完整的 API 节点表。将鼠标移到画布空白处，按 Ctrl+V。整组新节点获得新编号，避免误连到当前画布的同号节点。Ctrl+Z 一次撤销整组粘贴。焦点在文本输入框内时仍按文本粘贴。
- **缺少插件**时，未知节点用占位端口、原始标题和具名控件值显示。输出槽只根据实际引用推断。不能通过占位节点执行推理。安装匹配插件并刷新目录后，请重新打开源 API 文件，让程序用真实声明创建端口。直接运行旧占位节点会提示重新导入，避免把原有字段按新插件的顺序提交。

## 开关输入

内置 ComfySwitchNode 的两个分支共用一个类型声明。接入第一条数据线后，另一侧会限制为相同的类型，输出随之更新。布尔开关单独接线。没有下游连接时，移除两条分支会回到通配状态。类型冲突会保留原连线。旧版工作流按文件中的槽位读取，只有新建和从 API 恢复的节点才会按原版顺序排列三个输入。

## 恢复范围

API JSON 是按节点编号索引的对象，每个节点有 `class_type` 和 `inputs`，可以带 `_meta.title`。直接打开 JSON 文件时只接受节点表本身。若拿到的是请求体，选择其中的 `prompt` 对象。普通画布 JSON 仍按原路径读取。也支持[从 PNG、WebP 或历史任务恢复执行图](embedded.md)，其中完整画布优先。

1. 根据当前目录恢复控件、端口、种子控制、动态组合和自动增长输入。处理WeiLin 提示词编辑按钮的两种保存值，以及 ImpactSwitch 的动态输入。
2. 按输入名和上游输出序号接线，识别 `__value__` 包装的数组常量。坏引用、非法槽号、循环依赖或已知节点中无法映射的参数会使整次导入失败。打开失败不改变当前文档。
3. 按原版规则扁平化子图路径。例如 `2:6` 转为 `2_6`，若与现有编号冲突则继续补下划线。自动排列按依赖分列，间距为 100 个画布单位，另给标题留出 30 个单位。使用 Rust 实际测出的控件尺寸，因此坐标可能与浏览器不同。
4. API 不含原始画布布局、分组、几何分线点、未参与执行的节点或子图定义。这些信息无法从 API 恢复。导出的参数足以重建执行图时，仍需同版本插件与模型才能复现推理结果。

[随机图库恢复](board.md#从执行图恢复随机图库)支持在固定版离线目录中检查扩展版的选图、种子、搜索条件和连线。固定版不能直接执行随机算法。若没有图库插件，节点仍按未知类型处理。

## 命令行

```powershell
$exe = '.\target\release\Better-CUI.exe'
$src = 'examples\api\gradient.json'
& $exe $src --server http://127.0.0.1:8188
& $exe $src --catalog object_info.json --import-api target\restored.json
& $exe $src --catalog object_info.json --render target\restored.png
& $exe target\restored.json --catalog object_info.json --export-api target\round.json
```

交互窗口、转换和截图均可用 `--catalog` 离线打开，`object_info.json` 需要是对应后端的完整节点目录快照。转换、导出、截图都要求新的目标路径。请保留源 API 文件。

## 核对记录

- [原版脚本](../scripts/compat/api_import.py)在隔离版 ComfyUI 里生成 API，独立调用原版导入，再打开 Rust 恢复的画布。8 组样例覆盖普通出图、子图、无输出、分支、批次、视频、编号碰撞和空图。依赖列、列内顺序、留白下限、连接目标与执行字段一致。浏览器不排队。
- [文件与画布测试](../src/app/output_tests.rs)覆盖打开、修改、撤销、另存、粘贴、错误回滚。隔离服务只执行合成渐变图，原始画布与 API 恢复画布输出的 393,216 个像素完全相同。
- [内存往返测试](../src/api_import/tests.rs)只读扫描原有的 17 份工作流。其中 13 份可生成 API，全部能恢复成画布，并在编号映射后逐字段往返一致。224 个节点与 257 条连线通过验证，没有静态节点重叠。没有把用户 API 写入文件或发送给后端。原始工作流仍有 3 份缺少插件，1 份图库版本不兼容，1 份为无输出草稿。

Windows 2160×1350 隐藏窗口加载 API 渐变样例并打开导出对话框，12 秒绘制 5,524 帧，帧间隔 P95 为 3.35 毫秒。另在 59 节点的真实主画布上平移、缩放 7 秒，绘制 4,190 帧，P95 为 2.34 毫秒。合计 9,714 次采样，前端进程的本地和非本地显存峰值均为 0 字节，独立 CUDA 进程的阳性对照可检测到非零用量。测量不含系统桌面合成、模型和浏览器进程，不能排除采样间隙的瞬时分配。详见[测试记录](api-import-test.txt)。

在[隔离服务](compatibility.md)运行时可重复合成测试。检查本地样本需要显式指定工作流目录，默认跳过。

```powershell
$env:BETTER_CUI_TEST_SERVER = 'http://127.0.0.1:18189'
cargo test --release --locked -- api_import --test-threads=1 --nocapture
cargo build --release --locked
.\target\test-venv\Scripts\python.exe -B -X utf8 scripts/compat/api_import.py
cargo run --release --locked --features metrics -- examples/api/gradient.json --catalog object_info.json --api-preview --probe --hidden
cargo build --release --locked
```


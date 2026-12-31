# 导出 API 格式

先连接后端或打开[离线节点目录](missing.md)，在「文件 → 导出 API 格式…」中查看节点编号、类型、输入数量和输出标记。可以复制完整 JSON，也可以导出到一个新的 `.json` 文件。

![无输出的四节点草稿，导出窗口提示先接上预览再运行](api-draft.png)

- 以打开对话框时的工作流为准，包含未保存的编辑。即使正在编辑子图，导出也从根图开始，并按实际使用的实例展开。大图只绘制列表的可见行。复制和保存使用同一份完整快照。
- 菜单使用当前窗口的节点目录。新装插件后，请刷新在线目录或重新导入最新快照。打开导出窗口不会提交任务、推进种子或将工作流标为已保存。文档或节点目录更新时会丢弃过期的快照。
- API JSON 含提示词、节点参数和输入文件名，分享前请检查内容。文件不保留编辑布局。要继续编辑，请另行保存普通工作流。导出不会覆盖已有文件。
- 如果没有启用的输出，仍可保存参数并用作 API 草稿。全部节点都禁用时会得到空对象 `{}`。运行前可以[接上预览](preview-ports.md)。缺少节点定义、参数无法映射或引用无效仍可能导致导出失败。
- 有输出时，从每个启用输出沿执行图里的连线回查必填输入。闲置分支上的普通必填项和可增长输入可暂时为空，节点仍在导出结果中。接回输出后会重新校验。无输出的草稿保留完整的必填项检查。缺少节点类型、损坏的连线和无效模板仍会阻止导出。

需要重新编辑时，加载对应目录后按 Ctrl+O 打开 API 文件。也可把复制的 JSON 粘贴到已有画布。详见[从 API 恢复画布](api-import.md)。

对于包含[动态提示词](dynamic-prompts.md)的工作流，可在导出窗口查看本次结果。点击「重新抽取」会更新快照中的全部动态字段。复制和导出不会再次抽取。使用 `--prompt-preview` 可直接打开结果视图，此模式要求存在可展开的字段，窗口及截图中会显示部分正文。

## 命令行

```powershell
$exe = '.\target\release\Better-CUI.exe'
$doc = 'examples\preview-ports.json'
& $exe $doc --api-preview --server http://127.0.0.1:8188
& $exe $doc --export-api target\draft.api.json --server http://127.0.0.1:8188
& $exe $doc --check --server http://127.0.0.1:8188
```

示例图包含两段文本、一张底图和一张遮罩。第一条命令显示导出对话框，第二条命令写入 4 个节点并报告没有输出，第三条命令返回非零状态。脚本要求导出结果带有输出时，可同时指定 `--check --export-api 路径`，检查失败时不创建文件。`--only-output` 仍要求指定有效输出节点。

命令行导出可用 `--catalog object_info.json` 代替 `--server` 离线核对。目录检查 `--audit 文件夹 --check` 中的 `api_exportable` 统计能转换为 API 格式的文件数，`drafts` 为其中没有输出的文件数。`compiled` 仍要求至少一个启用的输出。所有计数都是本地检查，不验证模型和实际推理。

## 验证

[浏览器对照脚本](../scripts/compat/api_draft.py)在本机隔离版原前端执行 `Comfy.ExportWorkflowAPI`，填写文件名，读取下载文件，逐字段核对 Rust 的离线导出。共 8 个合成样例，覆盖无输出、两种文本开关接线状态、普通图和子图、两种图禁用预览后的状态以及全部禁用。每例都核对单独检查、检查后导出及拒绝覆盖源文件。测试不提交任务。

[界面测试](../src/app/output_tests.rs)从文件菜单模拟鼠标操作，在 egui 输出层验证复制内容，未改动系统剪贴板。另验证取消、未保存修改、目录更新、文件重名和无效节点。另存对话框的系统界面未自动点击，实际文件写入由命令行和界面共用的函数验证。

本机 17 份文件中，12 份通过运行前检查，1 份三节点的无输出文本草稿也可导出。其余 4 份中有 3 份缺少相应节点声明，1 份需要随机选图扩展版。检查用户文件时只在内存中转换，没有落盘 API 文件或提交任务。原文件 SHA-256 集合未变。

使用本机节点目录快照在 2160×1350 隐藏窗口测量，导出窗口保持打开，底层画布平移和缩放。三节点草稿录得 8,444 帧，帧间隔 P95 为 2.13 毫秒。59 节点主图生成 48 个 API 节点，其中 5 个输出，录得 5,371 帧，P95 为 3.37 毫秒。每组 12 秒，合计 13,815 次采样，Rust 前端进程的本地和非本地显存峰值均为 0 字节。独立 CUDA 阳性对照检测到非零占用。测量范围不含桌面合成、系统文件对话框、浏览器或模型进程，也不能排除采样间隙的瞬时分配。详见[本次实测](api-draft-test.txt)。

在已准备好的[隔离服务](compatibility.md)环境中复测。临时的节点目录快照须来自同版后端的 `/object_info`。

```powershell
cargo build --release --locked
.\target\test-venv\Scripts\python.exe -B -X utf8 scripts/compat/api_draft.py
cargo test --release --locked -- api_draft_ --test-threads=1
cargo run --release --locked --features metrics -- examples/preview-ports.json --catalog object_info.json --api-preview --probe --hidden
cargo build --release --locked
```


# 没有输出时如何查看中间结果

打开[四路示例](../examples/preview-ports.json)，点击「运行」。图里有两个文本输入、一张底色图和一张遮罩，没有输出节点。程序读取后端节点目录，编译发现缺少输出后会先弹窗，**这一步不会提交工作流**。

![四个可接入的端口，默认未勾选](preview-ports.png)

1. 勾选「片段 A」「底色」「蒙版」。可以按节点编号、名称或类型搜索。筛选不会取消之前的勾选，底部有选中总数和「清空选择」。打开时若画布已有选区，会预选所选节点的第一个可用端口。
2. 「只接上预览」把新节点和连线加入当前画布，不执行。要回到修改前的画布，用一次 Ctrl+Z。没有保存前原文件保持不变。
3. 「接上并运行」会先检查新增分支是否可编译，通过后接线并提交。示例中选择这三路后可见片段 A 的文本、底色图和遮罩图。原来的片段 B 不参与执行。执行仍会将**完整工作流**作为历史元数据发送给所连接的后端。撤销改图不会撤回已提交的任务。
4. 已有输出时，从「分支 → 为多个端口接上预览…」进入。只需要一个预览时可右键来源节点选择「添加预览」。网络中断或提交时后端配置变化可能导致运行失败，这时画布保留已接上的预览，仍可撤销。

图片接入 PreviewImage，遮罩先经过 MaskToImage，音频接入 PreviewAudio。支持 VideoTrim 的后端可[预览完整视频](video-edit.md)，默认保留原片时长。缺少对应声明时 VIDEO 端口仅预览文字。其余类型使用 PreviewAny。实际预览内容由节点和上游数据决定。缺少所需的预览插件时，对应选项不可用。共享子图修改会影响所有实例。要执行具体实例，请先从父画布进入该实例。

只有在整图编译已通过节点与输入检查、但找不到启用的输出时，运行入口才会给出选择器。程序不会替用户把未连线的输入连起来，不会猜测文本开关应选哪一路，也不会自动开启任何保存节点。关闭对话框会丢弃这次选择。

若只需查看节点参数，可以直接[导出 API 草稿](api-draft.md)。导出不会添加预览，也不会触发运行。

## 验证

在已准备的[隔离服务](compatibility.md)上使用本地合成数据。启动服务后在另一个终端执行以下命令。浏览器比较需要 Edge 和 Playwright。

```powershell
$env:BETTER_CUI_TEST_SERVER='http://127.0.0.1:18189'
cargo test --release --locked runpath_ -- --test-threads=1 --nocapture
cargo build --release --locked
python -B -X utf8 scripts/compat/preview_ports.py
./target/release/Better-CUI.exe examples/preview-ports.json --preview-ports --server $env:BETTER_CUI_TEST_SERVER --render target/ports-example.png
cargo run --release --locked --features metrics -- examples/preview-ports.json --preview-ports --server $env:BETTER_CUI_TEST_SERVER --probe
```

截图路径须为新文件。最后两条命令只展示选择器。也可将 `--server` 换为 `--catalog object_info.json` 配合 `--render` 完全离线截图。测试中只有仓库的合成图会被提交。

[测试记录](preview-ports-test.txt)包含本机原文件的只读统计、合成图的真实点击与后端历史、原版前端独立接线、窗口显存及 CUDA 合成推理。17 份原始工作流仍有 12 份能直接完整编译。另有一份无输出的文本图，在内存副本中单独接入 4 个候选端口中的任意一个，或同时接入所有端口，整图都可编译。没有执行这些副本，不能据此断言未接线的文本开关会产生用户希望的内容。

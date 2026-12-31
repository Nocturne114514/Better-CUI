# 子工作流蓝图

蓝图把一个子图实例和它引用的定义保存为可复用的工作流。放置后可以双击进入子图继续编辑，主画布上两次放置的实例各自拥有独立定义。修改已放置的实例不会回写蓝图文件。

![渐变工作流与本地蓝图目录](blueprints.png)

## 查找和放置

1. 在画布上按 **N**，点「蓝图」。连接后端后，程序在后台读取全局蓝图和当前用户的蓝图。多用户服务用 **W** 选择工作流用户，再回到节点库。浏览器新增文件后点「刷新」。没有服务时用「导入」选择本机蓝图 JSON。
2. 进入「用户」或其他分类，或输入标题、别名、`i:IMAGE`、`o:MASK` 等筛选。回到「根目录」可搜索全部节点。双击空白处打开的搜索器和从端口拖出的搜索器也能查找已经加载的蓝图。
3. 从列表拖入主画布或子图，或单击条目，在画布上再次单击放置。按 Esc 取消。需要自动接线时，从端口拖出搜索。只会显示有可连接端口的结果。放置和接线共用一次撤销。
4. 按 **Ctrl+Z** 撤销，**Ctrl+Y** 重做。分线点、分组、内部边、嵌套子图和代理控件随定义一起复制。编号会按目标文档重排。

## 创建和保存

在当前画布中只选中一个子图节点，按 **N** 打开节点库后点「蓝图」。

- 「导出选中」保存本机 JSON。可再用「导入」将文件加入当前窗口。导入项在切换服务、用户或关闭窗口后清除。
- 「保存到账号」需要填写新名称。保存对象包含所选子图内部的节点、参数、提示词和可达的嵌套定义，外部连线会断开。只对当前连接的后端发起新建请求。文件保存在相应账号的 `subgraphs` 目录，重名会停止保存，已有文件不会被覆盖。
- 在线蓝图改名、覆盖已有蓝图和删除仍需在原版操作。程序不会下载安装蓝图提及的模型或插件。成功放置只能说明结构可编辑。

## 兼容性边界

本机原版 1.58.5 通过 `/global_subgraphs` 读取全局目录，用户目录由 `/userdata` 提供。客户端沿用原版 local 环境对发行方式和自定义节点依赖的筛选。虚拟类型 `SubgraphBlueprint.*` 只用于检索，工作流和执行图使用实际子图定义。单份在线数据限制为 16 MiB，加载批次的总预算为 128 MiB。

部分旧蓝图把同一条输出边登记了多次。读取副本时，同一来源到同一输出的重复边保留第一条。普通输入只保留该端口明确引用的候选。无法判定来源的冲突会报错。Rust 还会补齐边界输入的反向索引。遇到异型连线会在放置后提示核对。此处理不会改写原文件。

旧版的代理表可能同时包含已公开的输入和内部控件。加载时按定义的端口顺序整理位置值，保留明确的空值、零和空串。生成后策略和画布预览不会产生虚假的执行端口。遇到无法确定的内部默认值或未知的控件引用，程序会保留整份旧表并在放置后提示。这时可进入子图核对参数。测试目录中 `Pose to Video (LTX 2.0)` 的共享控件缺省值冲突，`Text to Audio (ACE-Step 1.5)` 使用了未支持的 PrimitiveNode 代理，仍需保留旧表。

当前安装版本的 `Depth to Video (ltx 2.0)` 和 `Pose to Video (LTX 2.0)` 分别存在 INT 边界接到 COMBO 和 BOOLEAN 控件的记录。原版重载保留了正向边，Rust 保留这些端点，补上边界索引。使用前请核对内部连线和模型参数。没有执行这两个模型。

## 复测

使用已配置的[隔离环境](compatibility.md)。浏览器脚本会启动独立的临时 CPU 服务，绑定 127.0.0.1 的 18199 端口。只在合成账号中新建文件，浏览器不访问用户工作流。截图和显存回放使用项目示例，不使用真实账号。

```powershell
$env:BETTER_CUI_BLUEPRINTS = (Resolve-Path 'target/comfy-test/blueprints').Path
cargo test --release --locked --features metrics blueprint_ -- --nocapture --test-threads=1
.\target\test-venv\Scripts\python.exe -B -X utf8 scripts/compat/blueprints.py
cargo run --release --locked -- --node-library-probe object_info.json --blueprints --render demo.png
cargo run --release --locked --features metrics -- --node-library-probe object_info.json --blueprints
cargo build --release --locked
```

[测试记录](blueprints-test.txt) · [原版对照脚本](../scripts/compat/blueprints.py)

# 动态提示词与抽取预览

![同一份导出快照里的提示词、换行标记及重新抽取按钮](dynamic-prompts.png)

打开[灯塔示例](../examples/dynamic-prompts.json)，连接支持 CreateBoundingBoxes、Flux3LayoutPrompt、PreviewAny 的 ComfyUI。示例使用空布局，只输出文字，不需要加载模型。

1. 在「文件 → 导出 API 格式…」里点击「查看动态提示词」。每项会标出执行节点路径、类型、字段名和本次结果。悬停可看保留换行的前 280 个字符，复制或保存包含完整值。
2. 点击「重新抽取」可刷新当前导出窗口中所有模板。即使连续两次选中同一个词，抽取也有效。复制 API JSON 和导出文件使用最后一次看到的快照。
3. 关闭窗口，按 Ctrl+Enter 运行。每个提交项独立抽取，结果可以与导出预览不同。要复用特定结果，可复制导出的实际文本到原控件，去掉不再需要的抽取语法。普通工作流和任务附带的工作流元数据仍保留原始模板。

## 语法与边界

- 仅对当前目录明确声明 dynamicPrompts 为 true 的 STRING 控件展开。普通字符串、笔记和上游业务节点的输出不会再次展开。通过 [Primitive](primitive.md) 提供的字面文本按目标控件解释。
- 大括号内用竖线分隔。每个候选等概率，允许嵌套与空项。例如 `{白色|{红砖|蓝顶}}` 的三种结果概率分别为二分之一、四分之一、四分之一。未闭合的选择块按原版读到末尾。实际展开超过 64 层时停止并定位到输入。
- 用 `\{`、`\}`、`\|` 保留字面符号。注释在处理转义前移除。双斜线直到行末为行注释，`/* … */` 为可跨行的块注释。网址中的双斜线也会生效，包含网址或代码时请检查实际导出值。末尾的单个反斜杠按本次对照的前端版本追加 undefined。
- 本功能与采样器种子独立。对照用例固定抽取分位点，实际执行不保证两次运行或两个前端产生相同随机序列。没有实现第三方通配词库或扩展语法。
- 布局节点的编辑状态和上次输入以数组保存，执行时带上字面值包装。已验证空布局传递和默认值。旧测试的非空框用了后端无法识别的尺寸字段，现已修正为像素格式。另见[边界框布局](boxes.md)的指针轨迹和实际输出对照。

## 复测

先按[隔离服务说明](compatibility.md)启动项目测试后端。原版浏览器只读取合成内容，阻止排队。队列测试单独提交八次灯塔示例。可选的 BETTER_CUI_TEXT_WORKFLOWS 指向本地工作流目录时，只在内存副本上替换提示词并检查执行图。

~~~powershell
$env:BETTER_CUI_TEST_SERVER='http://127.0.0.1:18189'
cargo build --release --locked
.\target\test-venv\Scripts\python.exe -B -X utf8 scripts/compat/dynamic_prompts.py
cargo test --release --locked --features metrics dynamic_prompt -- --include-ignored --test-threads=1 --nocapture
cargo run --release --locked --features metrics -- examples/dynamic-prompts.json --prompt-preview --server $env:BETTER_CUI_TEST_SERVER --probe --hidden
cargo build --release --locked
~~~

[测试记录](dynamic-prompts-test.txt) · [Rust 处理逻辑](../src/dynamic_prompt.rs) · [原版对照脚本](../scripts/compat/dynamic_prompts.py) · [API 导出](api-draft.md)

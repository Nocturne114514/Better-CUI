# 多行提示词和标签合并

![同一节点的规则和用户提示词可分别编辑，右侧和下方是合成测试回执](assistant.png)

## 画布

- 打开[提示词助手示例](../examples/assistant.json)。在自定义规则或用户提示词正文内单击编辑。中文组字期间保留草稿，提交后再写入工作流。Esc 结束编辑，Ctrl+Z 撤销。拉高节点可同时增大两个文本框。已接线的文本框显示「来自上游」，断开后恢复本地值。
- 通过当前后端的 `/object_info` 读取规则和服务选择，包括模型名。切换后端后已保存的选项可能不存在，画布会标黄并在属性面板提示。不会自动把文件里的规则或服务换成另一个。离线时也能查看和编辑已知布局的文本、种子及卸载开关。离线声明不用于提交。
- [标签示例](../examples/tags.json)可以切换阈值方式，修改各类别阈值和排除标签，合并两个不同的标签输出。此处的模型文件与服务名都是测试用占位值。在自己的环境运行前，需要选择已安装的模型、配置文件、规则与服务。正式的扩写和图片描述节点会按后端配置使用所选服务，可能向外部服务发送文本和图片。

![PixAI 的排除标签编辑和 V3 标签合并](tags.png)

## 跨版本端口

[旧版合并节点](https://github.com/sln77/ComfyUI-Tagger/blob/0094e546d6c90022fb3247bc679b683cdd134581/tag_combiner.py)有 4 个可选文本端口，[V3 版](https://github.com/sln77/ComfyUI-Tagger/blob/2805e3f33e6e9fb7262e75374df46187a246ba1c/tag_combiner.py)使用 2 到 50 个动态输入。程序依据服务目录识别版本。编译时只在执行图内按原端口编号映射。旧图只有一路有效输入时，V3 仍需补接第二路。

若工作流留有其他版本的插槽，可连接后端，选中 TagCombiner，在属性面板点击「按当前后端转换标签端口」。该操作在副本上重排普通线与悬空线的目标插槽，保留链接 ID，校验通过后记为一次撤销。可用 Ctrl+Z 反悔。新旧两组都有连接、存在不认识的端口，或目标版本容纳不下现有连线时，程序会报告问题。原图不会被覆盖。

## 证据与限制

[测试记录](assist-test.txt)区分了新旧发行版在相同节点目录下的编译数，以及新交互、执行结果与窗口统计。

- 测试服务使用固定版本的[提示词扩写](https://github.com/yawiii/ComfyUI-Prompt-Assistant/blob/e0587e6d50939ae05e92922f1ed2fce008c7f622/node/expand_node.py)和[图片描述](https://github.com/yawiii/ComfyUI-Prompt-Assistant/blob/e0587e6d50939ae05e92922f1ed2fce008c7f622/node/image_caption_node.py)声明和执行方法。图片经原版 JPEG 转换后交给本地记录器。截图中的文字是记录器返回的模型选项、卸载标记、规则和原文。两帧时只有最后一帧设置自动卸载。对照合并文本与每帧结果，也检查单帧、切换模型、内置规则和自定义规则。
- [PixAI](https://github.com/sln77/ComfyUI-Tagger/blob/2805e3f33e6e9fb7262e75374df46187a246ba1c/pixai_tagger.py)实际执行图像预处理、标签阈值、排序和排除，测试加载器提供具有固定概率的七个合成标签。两个版本的合并节点均执行原版方法，对照两种去重选项。
- 本机文件只读，149 个文本节点的副本覆盖 386 次编辑与撤销。混用新旧端口的一份本机图还检查了连线顺序、撤销与重做。测试没有读取用户的服务配置、向外部模型发请求或提交本机工作流。用户实际模型、服务是否可用以及输出质量仍待验证。

## 复现

在[已有隔离测试环境](compatibility.md)运行下列准备脚本。它校验上游源码压缩包的 SHA-256，在项目测试目录生成插件子集。启动 18189 的 CPU 服务时在原有白名单中加入 `better_assist_fixture`。

```powershell
.\target\test-venv\Scripts\python.exe -B -X utf8 scripts/compat/stage_assist.py
```

服务启动后运行。先执行 Rust 测试生成迁移后的合成图，再与原版浏览器重存结果对照。完整回归可在其他验证选项基础上加 `-Assist`。

```powershell
$env:BETTER_CUI_TEST_SERVER = 'http://127.0.0.1:18189'
cargo test --release --locked -- assist_ inline_local --include-ignored --test-threads=1 --nocapture
cargo build --release --locked
.\target\test-venv\Scripts\python.exe -B -X utf8 scripts/compat/assist.py
cargo run --release --locked --features metrics -- --assist-smoke --server http://127.0.0.1:18189 --probe
cargo run --release --locked --features metrics -- --tags-smoke --server http://127.0.0.1:18189 --probe
cargo build --release --locked
```

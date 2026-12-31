# 在父画布调整子图参数

打开[缩放示例](../examples/bindings.json)，连接 ComfyUI 后点击「刷新节点」。选中「子图 · 缩放与预览」，在属性面板或节点的「插值算法」一行切换到 `lanczos`，保留缩放倍数 `0.5`，按 Ctrl+Enter。示例只使用内置节点，预期父画布显示一张 384 × 256 的渐变图。

![在父画布选择 Lanczos 并显示输出](bindings.png)

- 候选项超过 24 个时可输入部分名称筛选，忽略英文大小写。列表只绘制可见行。数值框旁边显示后端声明的范围，保留原始数字的精度。
- 实例仅有一个多行文本参数且没有可见预览时，可直接单击画布中的文本区编辑。区域太小时使用弹窗。多参数实例通过属性面板或浮窗编辑。
- 属性面板使用公开端口的标签。悬停可查看协议名和实际节点字段。标签、控件名和数组位置可能不同。修改同步到当前实例的位置数组和具名表，不修改共享定义。已接线输入优先使用上游值。
- 追踪边界时同时核对边表、端点和目标输入的反向索引，嵌套最多追踪 24 层。无法唯一定位的连线、动态端口或缺失的插件声明保留通用编辑方式。列表刷新不会自动替换旧模型名。离线时可用的声明少于已连接的后端。

## 复核

在仓库根目录运行。以下示例使用隔离的测试后端，仅提交仓库内的合成图。浏览器只编译和重存，脚本另调用 Rust 测试执行一次合成图。浏览器对照需安装 Playwright 并有本机 Edge。

```powershell
# 在单独的终端启动隔离服务
./scripts/serve-compat.ps1

# 在第二个终端执行
$env:BETTER_CUI_TEST_SERVER='http://127.0.0.1:18189'
cargo test --release --locked binding_ -- --test-threads=1 --nocapture
cargo build --release --locked
python -X utf8 scripts/compat/bindings.py
./target/release/Better-CUI.exe examples/bindings.json --inspect 8 --server $env:BETTER_CUI_TEST_SERVER --render target/inspect-8.png
```

最后一条命令只读取后端的节点目录并截图，不排队。未显式传入 `--server` 的 `--inspect` 截图仍可离线完成。截图路径需要是新文件。

[本轮验证记录](bindings-test.txt)中，17 份工作流的 6 个实例共 36 个参数均能追踪到内部字段，33 个取得控件声明。另 3 个来自两处 `MiniMaxH3LoRACompatibilityLoaderT8Advanced.lora_name` 和一处 `DenoMiniMaxH3AccLoader.acc_lora`。隔离服务没有这两类插件的声明，未推断其模型列表。用户工作流没有提交给后端或浏览器。

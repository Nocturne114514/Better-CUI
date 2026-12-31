# 状态开关和子图控件修复

打开[无模型示例](../examples/status-switch.json)，单击反转开关的 `enabled` 行。启用时图像取反，关闭时反色节点旁路，背景色直接进入预览。Ctrl+Z 同时撤销开关值和目标模式。未接线的普通布尔字段也可直接点按。已接线输入由上游决定，属性面板里仍可改断线后的默认值。

![示例关闭反转，反色节点显示旁路标记](status-switch.png)

## 控制方式

- 对照版本为本机工作流记录的 [DaSiWa 前端脚本](https://github.com/darksidewalker/ComfyUI-DaSiWa-Nodes/blob/25eb3ed87d4730229dbd707678d662269e78f410/js/node_status_switch.js)和[节点声明](https://github.com/darksidewalker/ComfyUI-DaSiWa-Nodes/blob/25eb3ed87d4730229dbd707678d662269e78f410/nodes/nodes_status_switch.py)。Rust 在本地实现控制逻辑，打开文档不会执行插件脚本。
- 将目标节点任一输出连到 `target_01`。接通后新增一个空位，最多 99 个。断开时只删除末尾多余空位，保留中间空位和悬空线占用的位置。
- `trigger_on` 决定哪个布尔值启用目标。另一状态由 `action` 决定，可以禁用或旁路。同一目标由多个开关控制时按图中节点数组的最后一个开关计算。禁用后下游可能缺少必填输入，此时编译器会指出缺失字段。
- `enabled_out` 将有效布尔值传到下一只开关，各开关独立解释触发方向。编译时移除状态开关和控制线。普通布尔消费者会得到字面值，避免悬空 API 连接。该用途与原版的完整兼容性尚未验证。循环控制链会阻止提交。
- 支持旧 Reroute、布尔常量、实例控件和来自父图的布尔接线。只能在后端执行后才知道的布尔输出不能可靠预测。没有可读取值时沿用本地值。
- 共享定义有多个实例时，画布通过进入实例的路径选择状态，编译时也按实例分别计算。诊断中任一实例需要的插件都列为必需。两个实例状态矛盾时保留定义原来的模式，原版如何处理这类共享定义仍需复测。

## 旧图修复

若外层开关显示模型名，或 LoRA 文件名和强度的类型错位，选中子图并打开属性。出现黄色提示时，悬停「按内部值修复」检查替换清单。点击后仅修改当前实例，可撤销。建议核对后另存。没有证据证明内部值就是原作者最后一次选择的值。

修复只接受单一对应关系，跳过已接线的外层输入。当前处理 DaSiWa 的布尔开关和 LoraLoaderModelOnly 的名称、强度。合法的值保持原样。仅打开、运行或保存不会自动采纳建议。

## 验证

[测试记录](switch-test.txt)包含完整回归、窗口指标和隔离推理。17 份本机工作流只在内存副本上回归。共找到 5 个提升的开关和 9 个受控目标，其中一个实例的 4 个类型异常值能从内部节点恢复。逐个切换并确认只改变预期目标，撤销后与原文档一致。测试没有覆盖真实模型权重。

在[已有隔离服务环境](compatibility.md)中，先执行以下命令。准备脚本只将校验过 SHA-256 的开关源码放入测试目录。重启 18189 测试服务时在原白名单追加 `better_switch_fixture`。

```powershell
.\target\test-venv\Scripts\python.exe -X utf8 scripts/compat/stage_switch.py
```

另开窗口，测试会生成两个合成子图文件。原版对照使用 Edge 的隔离会话，仅比较序列化和执行图。

```powershell
$env:BETTER_CUI_TEST_SERVER = 'http://127.0.0.1:18189'
cargo test --release --locked switch_ -- --include-ignored --test-threads=1 --nocapture
cargo build --release --locked
.\target\test-venv\Scripts\python.exe -X utf8 scripts/compat/switch.py
cargo run --release --locked --features metrics -- examples/status-switch.json --probe
cargo build --release --locked
```

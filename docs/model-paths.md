# 工作流里的模型路径

从「文件 → 检查模型路径」打开。已连接时使用当前节点目录，切换服务或增删模型后先点「刷新节点」。有 [object_info 快照](missing.md) 时可以断网检查。窗口只核对文件名，不加载权重、不下载文件、不提交任务。

![模型路径检查中的原值、目录候选、重名、空列表与旁路标记](model-paths.png)

1. **核对路径。** 每行显示控件所在的图、节点编号和加载器字段。已精确匹配的值只计数。目录里找不到选项时，文件仍可能存在于其他位置。
2. **选取文件。** 可以勾选给出的建议，或点「选择…」手动选择加载器接受的完整相对路径。长列表可以搜索。点「返回检查列表」放弃本次选取。「定位」会关闭检查并选中控件所属节点，放弃全部未应用的修改。
3. **应用。** 只有已勾选的行会写回当前工作流。Ctrl+Z 一次撤销整组。不会自动保存、重新执行或更改启用状态。切换标签、重载节点目录和修改文档会关闭检查。

| 标记 | 处理方式 |
| --- | --- |
| 分隔符不同 | 目录、文件名和大小写相同，仅斜杠不同。可用「勾选分隔符差异」集中选择 |
| 同名候选 | 其他目录有一个文件名和扩展名完全相同的选项。名称相同无法证明权重相同，建议先核对来源 |
| 多个同名文件 | 不猜测目录，手动选择 |
| 无同名项 | 可手动选另一个文件，或保持原值 |
| 目录无选项 | 缺少可用的候选列表，检查插件版本和节点目录 |
| 控件记录冲突 | 位置值和具名表不一致、旧代理布局或动态控件等情况。请核对原节点 |

## 检查范围

覆盖[模型库](models.md)登记的原生文件控件，包括一个加载器里的多个文本编码器。遇到上游接线，跳过本地备用值。已提升的参数沿边界查找内部加载器，修改保存值的父实例，不会顺带修改内部模板。多重连接等无法唯一定位的提升参数不提供替换。修改共享定义本身会影响引用它的所有实例。

检查包含禁用、旁路和未使用的定义，标记使用节点自身保存的模式，不计算运行时开关。LoRA Manager 的短名列表、未登记的插件字段、动态生成的名称和后端实际文件内容不在核对范围内。目录快照可能过期。通过检查不保证模型能执行。

## 离线体验

[路径示例](../examples/model-paths.json)和[合成目录](../scripts/compat/model-paths-catalog.json)含演示用文件名，无需模型。示例用于编辑和撤销，没有可执行输出。

```powershell
.\target\release\Better-CUI.exe examples/model-paths.json --catalog scripts/compat/model-paths-catalog.json --check-models
```

## 验证

[复测记录](model-paths-test.txt)区分合成目录、实际工作流与微型模型。使用已准备的[隔离环境](compatibility.md)启动 `.\scripts\serve-compat.ps1 -ShotDetect -MMAudio` 后另开终端。下列脚本仅向 18189 的隔离服务提交两种合成加载器图。可选的 `BETTER_CUI_TEST_LORA_NAMES` 和 `BETTER_CUI_TEXT_WORKFLOWS` 分别指定只读 LoRA 目录和只读工作流目录。

```powershell
$env:BETTER_CUI_COMPAT_SERVER='http://127.0.0.1:18189'
cargo test --release --locked model_paths -- model_library_local_names --include-ignored --test-threads=1 --nocapture
cargo build --release --locked
.\target\test-venv\Scripts\python.exe -B -X utf8 scripts/compat/model_paths.py
cargo run --release --locked --features metrics -- examples/model-paths.json --catalog scripts/compat/model-paths-catalog.json --check-models --probe --hidden
cargo build --release --locked
```

[字段检查](../src/models/paths.rs) · [对话框](../src/app/path_check.rs) · [操作和推理测试](../src/app/path_check_tests.rs)

# 缺少插件时编辑已有节点

打开[示例工作流](../examples/saved-controls.json)，单击左侧的「合并清单 · JSON」或右侧的「自定义提示词」「系统提示词」直接编辑。按 Esc 结束输入，再按 Ctrl+Z 撤销整次编辑。输入已接线时，本地草稿保留，画布上禁止覆盖上游值。

![合并清单与两段提示词的 CPU 绘制示例](saved-controls.png)

在节点属性顶部点[查找参数](parameter-search.md)可缩短长表单。例如输入 `delete_sources` 定位清理开关。即使搜索其他字段，风险提示也会保留。

## 合并清单

示例默认关闭 `delete_sources`。本地打开它后，节点底部和属性栏会提示运行前核对删除源文件的风险。若这个开关已接线，实际值由上游决定。编辑器不会打开清单指向的文件，也不执行合并或删除。清单内容仅为排版示例。

空白正文允许保留。非空时，画布会提示 JSON 错误所在行，超过 256 KiB 后跳过即时检查。即使正文未完成也能保存。数字写法、换行与缩进保持原样。清单不响应提示词权重快捷键。

## 连接另一版插件后检查字段

`H3ConcatManifest`、`MossJSONPage` 和 `MMAudioMuxToSource` 使用能从旧文件核对的字段顺序读取位置数组。后端只调整字段顺序时，删除开关、正文和源视频路径仍按各自的名称传递。新增控件、改变控件类型或两套保存值发生冲突时，先在属性和缺失节点面板中核对提示。导出或运行受影响的分支时会停止，未受影响的分支仍可单独检查。

随机图库需要同时声明布尔型 `random_mode` 和整数型 `random_count`、`seed`。仅声明其中一两项时会显示版本不兼容。三项均不提供的固定版仍可使用[列表抽取或固定列表转换](board.md)。

## 离线识别

[字段表](../src/saved_widgets.json)记录了下列 12 种节点在本机工作流里的端口顺序和类型。读取时同时核对端口名、控件名、类型、位置数组和已有具名副本的键集合。即使外部工具将 JSON 对象按字母排序，编辑仍按位置数组同步。`llama_cpp_instruct_adv` 的种子后还有一个前端生成策略，单独占位。

| 节点 | 离线支持 |
| --- | --- |
| `H3ConcatManifest` | 清单正文、路径、文件名与布尔开关 |
| `llama_cpp_instruct_adv`、`llama_cpp_parameters` | 双文本框、种子与策略、数值参数 |
| `MMAudioMuxToSource`、`MMAudioModelLoader`、`MMAudioFeatureUtilsLoader` | 保存的视频路径、输出名称、音频参数和模型字段。两个标准加载器优先使用[核对过的完整表单](mmaudio.md) |
| `LayerUtility: ImageReel`、`LayerUtility: ImageReelComposit` | 图片文字、字号、边框等字段 |
| `DLSS5NeuralRender`、`DenoMiniMaxH3AccLoader`、`MiniMaxH3LoRACompatibilityLoaderT8Advanced`、`PathchSageAttentionKJ` | 保存的枚举值、数值与开关 |

未匹配布局时回到通用控件。不会把数值型开关强制转成布尔值，也不从本机推断服务端的模型列表。连接后端后优先使用其 `/object_info`。缺少插件仍会在检查时报告，离线字段表不能用于执行或生成缺失节点的输出。

[测试记录](saved-controls-test.txt)包括真实工作流内存副本上的重排、编辑、撤销，以及两个隐藏原生窗口的进程显存采样。示例不含真实工作流内容。

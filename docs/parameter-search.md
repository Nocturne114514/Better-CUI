# 在节点属性中查找参数

选中一个节点，在「属性 → 已选」中点「查找参数」。输入关键词后，匹配的参数仍可编辑，顺序与完整表单一致。搜索框有焦点时，Esc 退出查找并保留节点选区。也可点「关闭」。切换节点、画布或标签后自动清空。没有连接后端时也能查找已识别的普通表单。

![单节点查找的早期界面](parameter-search.png)

上图为加入「已选」与「全部节点」切换前的单节点界面。

打开[合成工作流](../examples/saved-controls.json)试用。选择右侧的提示词节点，输入「主体动作」找到第二段正文。直接替换正文时，该行在编辑期间保持可见，失去焦点后再按新值筛选。清空搜索词查看全部参数。查找本身不改变文档和撤销记录。

## 匹配范围

- 命中节点标题时显示整个普通表单。否则按参数名、已知标签、控件类型和当前标量值匹配。子图提升参数还可用内部字段名查找。类型词包括 `number`、`toggle`、`combo`、`text` 和 `customtext`，也能输入目录里的 `INT` 等声明。
- 已接线参数显示本地备用值和原有接线提示。修改备用值不改变上游接线。筛选前先检查可见性，隐藏字段不会因命中变为可编辑。组合框只查当前值，不查所有候选。
- 专用编辑器、操作按钮、连线修复和风险提示独立于普通参数筛选。LoRA 列表及 ShowText 使用专门的面板。多选与当前画布搜索见[按节点分组查找参数](parameter-groups.md)。跨图查找见[收藏参数](parameter-favorites.md)。
- [匹配实现](../src/app/params.rs)忽略大小写。对于不超过 32 个 UTF-16 单元的查询，按编辑距离和起点偏移计算，阈值为 0.30。4 个字符的词可在字段开头容忍一次替换，2 个字符的词要求准确。起点超过 30 个单元的正文片段不会命中短查询。更长的查询使用完整子串匹配，结果可能与原版分段匹配不同。对象和数组不转成字符串参加搜索。

## 复测

[合成表单](../scripts/compat/parameter-search.json)由 [Node 脚本](../scripts/compat/parameter-search.mjs)在本地加载 ComfyUI 前端 1.58.5 包内的 `searchWidgetsAndNodes`、`searchWidgets` 与 Fuse.js 7.0.0 核对。仅用于回归，不是 Rust 应用的运行依赖。原版和 Rust 分别核对同一份期望结果与顺序。

```powershell
node scripts/compat/parameter-search.mjs
cargo test --release --locked --features metrics parameter_query -- --nocapture --test-threads=1
.\target\release\Better-CUI.exe examples/saved-controls.json --inspect 2 --inspect-filter 主体动作
```

可选的本地复测只在内存中打开工作流。把 `BETTER_CUI_TEXT_WORKFLOWS` 指向含对应五种表单的目录，运行 `cargo test --release --locked --features metrics parameter_query_local_workflows -- --ignored --nocapture --test-threads=1`。隐藏窗口测量另需离线目录，使用带 metrics 的可执行文件和 `工作流.json --catalog 目录.json --inspect 节点编号 --inspect-filter 字段名 --probe --hidden`。命令行参数可能被本机工具记录，请使用无敏感信息的字段名。

[测试记录](parameter-search-test.txt)还包括中文输入、连续改写、精确大整数保留、关闭、撤销、切换节点和本机五种表单的只读检查。

## 本机实测

Windows x64，使用含 1,176 种节点的本地目录。17 份工作流共有 28 张画布、495 个节点、541 条连线。对下表五种表单各打开一次隐藏窗口，每轮 12 秒，2160 × 1350。每个窗口都只显示一个匹配的普通参数。没有提交任务，原文件的内容摘要均未变。

| 表单 | 搜索词 | 显存采样次数 | 帧间隔 P95（ms） | 最大间隔（ms） | 超过 16.67 ms 的帧数 |
| --- | --- | ---: | ---: | ---: | ---: |
| DanbooruGalleryNode | `random_count` | 4,125 | 4.51 | 11.73 | 0 |
| H3ConcatManifest | `delete_sources` | 5,007 | 4.08 | 19.94 | 1 |
| MMAudioMuxToSource | `audio_bitrate` | 2,270 | 9.37 | 39.13 | 10 |
| MMAudioTimelineSampler | `steps` | 2,339 | 7.66 | 112.69 | 10 |
| MossJSONPage | `layout_override` | 3,157 | 5.03 | 18.40 | 1 |

16,898 次前端进程 DXGI 采样中，本地和非本地峰值均为 0 B。测量覆盖窗口提交后各硬件适配器节点 0 的当前用量。采样间隙、桌面合成和模型进程不在范围内。测量期间另有发行版编译和离线审计。22 帧超过 16.67 ms，音频时间线窗口出现一次 112.69 ms 间隔。不能据此推断可见窗口的交互延迟或长期流畅度。

## 音频画布复测

首轮时间线最长帧中，界面处理耗时 39.361 ms，光栅化 12.419 ms，呈现阶段 59.754 ms，其中显存查询占 59.720 ms。该查询仅在测量版中启用。结束编译和整图审计后，用同一个测量程序各复测 12 秒。

| 表单 | 显存采样次数 | 帧间隔 P95（ms） | 最大间隔（ms） |
| --- | ---: | ---: | ---: |
| MMAudioMuxToSource | 4,026 | 4.26 | 9.71 |
| MMAudioTimelineSampler | 3,393 | 5.06 | 13.89 |

复测 7,419 次采样中，前端进程显存峰值仍为 0 B，没有超过 16.67 ms 的帧。两轮系统负载不同，复测未重现长帧，不能据此认定原因已消除。

普通发行版与测量版各自生成的合成示例 PNG 逐字节一致。前后两次工作流审计的输出也逐字节一致。当前隔离目录仍缺 4 类必需节点，随机图库版本仍不匹配，12/17 份原件可编译。能查找和编辑离线字段不代表相应插件可运行。

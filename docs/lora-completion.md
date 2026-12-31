# LoRA 标签自动补全

点击 LoRA Manager 加载器或堆叠器的「编辑列表」，或选中节点打开属性面板。在标签文本框的末尾输入逗号和模型名的一部分，例如 `, water`。用 ↑ 和 ↓ 选择，按 Tab、Enter 或单击候选写入标签。Esc 收起候选。确认文字后点「应用标签」。点「取消编辑」会放弃草稿，应用前的执行图仍使用原列表。

![LoRA 加载器中按 water 搜索，保留画布和原有权重列表](lora-completion.png)

## 离线体验

在项目根目录运行。示例目录提供测试节点声明与合成的模型选项，不含权重。用 `--inspect-filter` 打开 LoRA 专用编辑器时，会在草稿末尾预填关键词。可将节点 ID 改为 8 试用堆叠器。

```powershell
.\target\release\Better-CUI.exe examples\lora-stack.json --inspect 2 --catalog scripts\compat\lora-completion-catalog.json --inspect-filter water
```

- 候选来自当前节点目录里 `LoraLoader` 与 `LoraLoaderModelOnly` 的 `lora_name`。更换目录或重连会清掉旧索引。输入关键词无需联网。目录中没有这两类节点或缺少文件列表时，仍可以手动编辑。
- 输入框用逗号、换行和上一条标签的结尾确定替换范围。保留前导空格、光标后方的文字。可以输入模型名，也可以先输入 `<lora:`。已进入权重部分或光标落在完整标签内部时，方向键仍用于编辑文字。
- 忽略大小写，允许空格、下划线、短横线和英文单引号的差异。按完整名称、文件名开头、路径包含、忽略分隔符匹配的顺序列出至多 100 个结果。滚动时只创建可见行的控件。
- 两个加载器上报同一相对路径时，候选只列一次。列表已有的短名和跨目录重名项不会出现在候选中。重名时可用原生加载节点按完整路径选择。接线提供 `text` 或 `loras` 时不显示补全。
- 写入含目录的标签，采用默认强度 1 并追加逗号。单纯在末尾追加时，已有的加载顺序、权重精度、独立 CLIP 状态、锁定和禁用字段保持原样。明确重写标签时仍按完整文本解析。

## 原版对照和边界

对照固定提交的 [LoRA Manager 补全方法](https://github.com/willmiao/ComfyUI-Lora-Manager/blob/6d3f82976fd140499bcb000a3c078dbd31d98898/web/comfyui/autocomplete.js)与[合并方法](https://github.com/willmiao/ComfyUI-Lora-Manager/blob/6d3f82976fd140499bcb000a3c078dbd31d98898/web/comfyui/utils.js)。原版对照选择带目录和逗号的设置，模拟没有推荐权重以及单独提供模型或 CLIP 权重的响应。脚本核对原文件摘要，在 Node.js 中运行原版函数。十五组分词、匹配、文本写入及光标位置与 Rust 相符，其中一组未命中的名称仅用于独立测试插入函数。Rust 对照使用相同的测试数据。另核对原标签顺序 a、b 与加载列表 b、a 不同时，追加 c 的结果为 b、a、c。

默认使用本地模型名索引和本地排序。连接后可以开启[插件搜索和推荐权重](lora-online.md)。悬浮预览、筛选命令菜单及浏览器偏好设置尚未接入。测试没有加载完整的浏览器插件页面或用户模型。

## 复测

将两个链接中的固定版本 JS 文件放到 G 盘的测试目录后运行。脚本不会自动下载文件。

```powershell
$qa = 'G:\Cache\Better-CUI\lora-completion-qa'
node scripts/compat/lora-completion.mjs "$qa\autocomplete.js" "$qa\utils.js"
cargo test --release --locked --offline --features metrics lora_completion -- --nocapture --test-threads=1
```

启用[合成测试插件](compatibility.md)的隔离服务后，可在本机 18189 端口验证单层模型。只提交仓库中的校准工作流。实际用户文件另用 `lora_completion_local_graphs` 检查，需要 `BETTER_CUI_TEXT_WORKFLOWS` 和 `BETTER_CUI_IMPORT_CATALOG`，只操作内存副本。

```powershell
$env:BETTER_CUI_COMPAT_SERVER = 'http://127.0.0.1:18189'
cargo test --release --locked --offline --features metrics lora_completion_controlled_forward -- --ignored --nocapture --test-threads=1
```

## 验收记录

- 本机 17 份工作流中有 6 份共 12 个 LoRA 加载器。测试把一个合成候选加进目录快照的内存副本，通过 Tab 选择再点「应用标签」。原来的 66 行按原顺序逐项相等，包括标签顺序与列表不同的 3 个节点。撤销还原完整文档，用户工作流没有提交。
- 隔离服务运行[校准工作流](../examples/lora-stack.json)。一维线性层原先输出 8.7500，补全并应用 `Studio/Sage` 后输出 15.7500，符合新增秩一补丁的理论增量 7。禁用项保持关闭。未加载用户权重。
- 回归发现旧文件可能仅有列表，文本为空。现在只有文本前缀包含原来的全部完整标签时才沿用原列表。首次粘贴时会正确写入新的独立 CLIP 权重。
- 初次隐藏窗口测量中，操作系统焦点与控件焦点混用导致菜单提前关闭，该次结果作废。修复后用模拟窗口切换和真实隐藏窗口分别验证。测量只对可见区域内实际绘制过候选按钮的帧计数。
- 默认回归 625 项通过、94 项按配置跳过。单独启用隔离服务和本机文件后，25 项相关检查通过。两批有重叠。正式版和测量版截图的 SHA-256 相同。


### 显存与帧间隔

使用 2160 × 1350 隐藏窗口，每轮 12 秒。原版插件对照、隔离模型运算及编译均已结束。两份本机案例只在本地读取并使用离线快照，结果只计数。五轮均未提交任务。

| 场景 | 候选数 | 实际绘制帧数 | P95 帧间隔 | 最长帧间隔 |
| --- | ---: | ---: | ---: | ---: |
| 示例加载器，water | 6 | 4,028 | 4.30 ms | 8.79 ms |
| 示例堆叠器，Studio | 2 | 3,920 | 4.28 ms | 8.79 ms |
| 示例加载器，Paper | 3 | 3,817 | 4.73 ms | 10.61 ms |
| 本机 9 行加载器 | 3 | 4,374 | 4.17 ms | 12.57 ms |
| 本机列表顺序与文本不同 | 3 | 3,143 | 5.98 ms | 12.45 ms |

共 19,282 次 DXGI 前端进程显存采样，本地与非本地峰值均为 0 B。每一帧都有候选按钮在可视区域中绘制。该结果只覆盖本轮五个静止界面，未测量连续打字、桌面合成和后端模型的占用。详见[测试记录](lora-completion-test.txt)。

```powershell
cargo build --release --locked --offline --features metrics
.\target\release\Better-CUI.exe examples\lora-stack.json --inspect 2 --catalog scripts\compat\lora-completion-catalog.json --inspect-filter water --probe --hidden
```

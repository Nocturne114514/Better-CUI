# 外接 LoRA 栈

在加载器或堆叠器的标签框内输入模型名，按 Tab 选中后点「应用标签」。[自动补全与复测](lora-completion.md)说明了候选来源、排序和重名处理。

打开[示例画布](../examples/lora-stack.json)，左边两个 Stacker 分别维护自己的 LoRA 列表。中间的 Combiner 将三路输入合并后送给 Loader。第 1 路和第 3 路来自同一个节点，权重会参与两次计算。示例里的单元模型和文件名来自隔离环境，普通后端上可以离线查看和编辑。

![两份 LoRA 列表通过合并器与加载器连接到触发词开关](lora-stack.png)

## 如何编辑

1. 在「模型」里选择 LoRA 分类和 **Lora Stacker (LoraManager)**，拖动卡片新建节点。选中已有的 Stacker 后双击卡片可以追加条目。遇到相同短名时先检查完整路径，程序会阻止可能选错的追加操作。
2. 将 `LORA_STACK` 输出接到另一个 Stacker、Loader 或 **Lora Stack Combiner (LoraManager)**。接满合并器末尾的编号端口会增加空位。断开中间的连线时，后续编号和连线一起前移，至少保留两个编号端口。已有的 `lora_stack_a` 和 `lora_stack_b` 不改名。
3. 把 Loader 或 Stacker 的 `trigger_words` 接到 **TriggerWord Toggle (LoraManager)**。选中相连的节点，在属性面板点击「同步触发词」。如果经常改权重列表，可在模型库勾选「修改 LoRA 时联动」。更换服务后需重新开启。
4. 改动 `group_mode` 可以切换分组和平铺。组内可分别关闭成员。`default_active` 控制所有顶层开关，分组时保留子项开关。关闭 `allow_strength_adjustment` 会清除重新生成的词组强度。Ctrl+Z 可撤销这一整次操作。

### 在画布上调权重

放大到能看清行内按钮。蓝色左右箭头调节模型权重，默认一次 0.05，可以调到负值。点 **C** 展开金色 CLIP 控件。再次点击会用当前模型权重覆盖独立的 CLIP 值，按 Ctrl+Z 可恢复。点行名进入列表编辑器，可以设置本次会话的箭头步长。

![Loader 中的模型权重与独立 CLIP 箭头](lora-weight.png)

模型名称按完整路径精确匹配。仅调权重时，即使标签顺序和列表不同，其他标签、空格和提示词也按原文保留。名称重复、缺少对应标签、标签未写完或控件由上游接线提供时，画布箭头会提示原因并取消写入。旧工作流缺少 `expanded` 标记时，箭头按插件的旧版规则单独修改模型权重，显式收起后才会联动。

### 拖动、排序与批量开关

![拖动第一行手柄时，蓝线标出松手后的插入位置](lora-move.png)

| 位置 | 操作和效果 |
| --- | --- |
| 模型名称或蓝色数值 | 左右拖动模型权重，向右 100 个界面逻辑像素增加 0.10。显式收起时同时更新 CLIP。 |
| 展开后的金色数值 | 只调整该行的 CLIP。单击数字仍可打开列表编辑器。 |
| 表头中间 | 左右拖动，按比例调节每一行的模型和 CLIP，包括已禁用的行。向右 200 个逻辑像素放大至 1.10 倍。 |
| 每行的六点手柄 | 拖到另一行的上半部插在它前面，下半部插在它后面。加载顺序随列表改变，提示词中已有标签的位置保持不变。 |
| 表头左侧圆点 | 若所有行已启用，则全部关闭。其他情况下全部启用。 |
| 超出节点高度的列表 | 在列表上滚动逐行查看。将指针移回表头或画布空白处可继续缩放画布。 |

画布缩放不改变调权速度。单行拖动和批量缩放均以按下时的数值为起点，拖动预览保留两位小数，松手时写入数字。拖动范围为 −10 至 10，整组倍率范围为 0.01 至 3。箭头步长仅影响单击箭头。按 Esc 取消整次拖动，松手后按 Ctrl+Z 一次还原。需要跨越多屏排序时，先放大节点高度或使用属性面板的「上移」「下移」。

![LoRA Manager 列表与独立 CLIP 控件](lora-list.png)

[复测明细](lora-list-test.txt)记录了与[原版拖动处理](https://github.com/willmiao/ComfyUI-Lora-Manager/blob/6d3f82976fd140499bcb000a3c078dbd31d98898/web/comfyui/loras_widget_events.js)、[表头开关](https://github.com/willmiao/ComfyUI-Lora-Manager/blob/6d3f82976fd140499bcb000a3c078dbd31d98898/web/comfyui/loras_widget.js)的对照范围和执行验证。

### 触发词与分组

开启 `allow_strength_adjustment` 后，在词上滚动调整强度，默认每次 0.02，最低为 0。可以在属性面板修改本次会话的滚轮步长。词组右端的按钮可以单独切换组内成员，右键可复制词或进入组内编辑。在标签间空白处滚动可查看溢出的行。鼠标移回画布空白处即可继续缩放。

![分组成员编辑和触发词权重](trigger-wheel.png)

### 同步边界

合并顺序取决于数字编号。上游栈排在节点自身启用的列表之前。重复名称只向当前服务查询一次，每条连接在结果中保留各自的位置。触发词的括号内逗号不拆分，重名词的开关和强度按出现顺序匹配。不同实例共用一份词组时，全部来源必须一致。未连接的共享实例、循环引用、运行时列表和不能判断来源的栈会阻止相关写回。切换节点模式或改变接线后可以手动重新同步。

## 验证与边界

使用固定版本的 [Stacker](https://github.com/willmiao/ComfyUI-Lora-Manager/blob/6d3f82976fd140499bcb000a3c078dbd31d98898/py/nodes/lora_stacker.py)、[合并器](https://github.com/willmiao/ComfyUI-Lora-Manager/blob/6d3f82976fd140499bcb000a3c078dbd31d98898/py/nodes/lora_stack_combiner.py)、[动态端口回调](https://github.com/willmiao/ComfyUI-Lora-Manager/blob/6d3f82976fd140499bcb000a3c078dbd31d98898/web/comfyui/lora_stack_dynamic_inputs.js)与[触发词回调](https://github.com/willmiao/ComfyUI-Lora-Manager/blob/6d3f82976fd140499bcb000a3c078dbd31d98898/web/comfyui/trigger_word_toggle.js)。准备好[隔离测试环境](compatibility.md)后重新运行以下命令。

```powershell
.\target\test-venv\Scripts\python.exe -B scripts/compat/stage.py
.\scripts\serve-compat.ps1 -ShotDetect -MMAudio
```

保持服务运行，在项目根目录的第二个终端执行以下命令。

```powershell
$env:BETTER_CUI_COMPAT_SERVER = 'http://127.0.0.1:18189'
cargo test --release --locked lora_stack -- lora_list --include-ignored --test-threads=1 --nocapture
cargo build --release --locked --features metrics
.\target\test-venv\Scripts\python.exe -B -X utf8 scripts/compat/lora_stack.py
.\target\test-venv\Scripts\python.exe -B -X utf8 scripts/compat/trigger_wheel.py
.\target\release\Better-CUI.exe --trigger-probe-hidden
.\target\release\Better-CUI.exe --lora-list-probe-hidden
.\target\release\Better-CUI.exe examples/lora-stack.json --inspect 8 --models --server http://127.0.0.1:18189 --probe --hidden
cargo build --release --locked
```

[测试记录](lora-stack-test.txt)包含执行图、按钮、API 导回和窗口显存检查。浏览器只在回环地址加载合并器扩展和触发词回调，后者使用简化的控件容器。没有启动完整的 LoRA Manager 索引器、Vue 自动补全和用户模型。其他插件产生的运行时栈仍按原连线交给后端处理。过深或大规模展开、单个端口编号超过 4096 的 API 导入等情况有保护限制。

[画布调权测试记录](trigger-wheel-test.txt)包含对照[上游标签组件](https://github.com/willmiao/ComfyUI-Lora-Manager/blob/6d3f82976fd140499bcb000a3c078dbd31d98898/web/comfyui/tags_widget.js)、[LoRA 按钮回调](https://github.com/willmiao/ComfyUI-Lora-Manager/blob/6d3f82976fd140499bcb000a3c078dbd31d98898/web/comfyui/loras_widget.js)和[折叠规则](https://github.com/willmiao/ComfyUI-Lora-Manager/blob/6d3f82976fd140499bcb000a3c078dbd31d98898/web/comfyui/loras_widget_utils.js)的具体范围。浏览器仅用于测试，程序运行时不需要它。

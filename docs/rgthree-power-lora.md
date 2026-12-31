# Power Lora Loader (rgthree)

打开包含此节点的工作流，点击节点里的 LoRA 摘要进入属性面板。已有工作流可离线查看和编辑。新建节点或提交任务时，连接的 ComfyUI 需要安装并注册 `Power Lora Loader (rgthree)`。

## 编辑列表

- 从目录添加时，文件名取自后端常规 LoRA 加载器的缓存选项。也可以点「新增空行」，填写相对于后端 LoRA 目录的文件名，再勾选启用。空行默认禁用。
- 逐行启用、调整权重、上移、下移或移除。可一键启用或禁用所有条目。权重允许为零或负数。模型名、行内扩展信息与对应条目一起移动。按 Ctrl+Z 可撤销。
- 默认共用一个权重。勾选「分别设置模型与 CLIP 权重」后可以分别调整。切换模式时 CLIP 权重重新跟随模型权重。没有连接 CLIP 时，后端不会应用 CLIP 权重。

## 文件与执行图

程序保留工作流的 `widgets_values` 数组、头部、分隔符、按钮和条目内的附加字段。编辑时同步已有的 `widgets_values_named` 副本。仅打开或导出不会把新值写回原图。

执行图按当前列表顺序生成 `lora_1`、`lora_2` 等对象。禁用行仍携带 `on: false`，由插件跳过。单权重模式只发送 `strength`，双权重模式额外发送 `strengthTwo`，旧工作流中缺少的第二权重按前端规则补 1。

从 API 导入时，恢复顺序以输入对象的排列为准。原序号有空缺或调过顺序时，导出会从 1 连续编号。若同一份 API 里同时出现单、双权重，按后端逻辑把未指定的 CLIP 权重设为该行模型权重。原有的 model、clip 连线按输入名恢复。

## 支持范围

适用于标准 MODEL、CLIP 端口和保存在数组里的 LoRA 行对象。遇到未知权重模式、字段结构、端口或目录冲突，保留原工作流，列表只读，阻止按错误布局提交。启用行缺少文件名时需补齐或禁用。当前不调用插件的联网信息面板，不使用 `Match` 正则过滤目录。

实现依据为 rgthree-comfy 1.0.2612152349 的[前端列表](https://github.com/rgthree/rgthree-comfy/blob/274be266c91a00b99123230ba6b7cba210e48fd5/src_web/comfyui/power_lora_loader.ts)、[基础控件](https://github.com/rgthree/rgthree-comfy/blob/274be266c91a00b99123230ba6b7cba210e48fd5/src_web/comfyui/utils_widgets.ts)和[后端加载器](https://github.com/rgthree/rgthree-comfy/blob/274be266c91a00b99123230ba6b7cba210e48fd5/py/power_lora_loader.py)。提交时选择控件的规则参考 [ComfyUI 前端](https://github.com/Comfy-Org/ComfyUI_frontend/blob/240c5977f348f71e8276e5ec36c2b8b21cdcbffe/src/utils/executionUtil.ts#L130-L152)。

运行 `cargo test --offline --locked power_lora_` 可检查合成工作流、API 往返、异常格式与画布操作。测试使用虚构文件名，不运行第三方插件，不读取模型权重，也不验证实际推理结果。

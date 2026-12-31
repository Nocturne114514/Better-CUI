# LoRA Manager 插件搜索和推荐权重

在已连接的 LoRA Manager 加载器或堆叠器中，打开「编辑列表」或节点属性。勾选「插件搜索」，在标签末尾键入逗号和新搜索词，例如 `, Paper -light -graphite`。这个例子要求路径中包含 Paper，并排除含有 light 和 graphite 的条目。用 ↑ ↓ 选择，按 Tab、回车或点击候选。等推荐权重写入草稿后点「应用标签」，一次撤销可还原原列表。

![合成工作流的属性面板中，插件搜索显示 Paper 目录的候选](lora-online.png)

- 默认启用[本地搜索](lora-completion.md)。离线快照不提供插件开关。目录刷新、切换服务会清空候选、待处理请求和开关状态。勾选开关不会自动查询已有草稿。开启后，同一连接下其他 LoRA 标签编辑器也会使用此设置。
- 停止输入 200 毫秒后，向当前服务发出[相对路径查询](https://github.com/willmiao/ComfyUI-Lora-Manager/blob/6d3f82976fd140499bcb000a3c078dbd31d98898/py/routes/handlers/model_handlers.py)。查询内容是光标前当前片段，可能包含自由文本。不希望发送这些文字时请保持本地搜索。勾选「沿用筛选」会让服务使用 LoRA Manager 管理页面保存的条件。无结果时保持空列表，查询错误时可关闭插件搜索再输入。
- 服务器提供排序，最多取 100 项。丢弃无效相对路径、已有的短名以及返回结果或本地目录能识别的同名歧义。无法检测当前返回集和本地目录之外的重名文件。
- 仅在选中插件候选后才按文件路径获取[推荐权重](https://github.com/willmiao/ComfyUI-Lora-Manager/blob/6d3f82976fd140499bcb000a3c078dbd31d98898/py/routes/lora_routes.py)。读取 `strength`、`clip_strength` 或 `clipStrength`，可单独给 CLIP 指定权重。缺失、超时或无法解析时，模型强度取 1，未指定的 CLIP 跟随模型。仍可手动修改后再应用。Esc 可放弃等待中的补全。手工改字、切换输入框或取消编辑后，迟到的响应不会改写草稿。
- 这些请求在后台运行，每次最多等待 2 秒，响应体上限 1 MiB，禁用代理和重定向。草稿不参与推理，应用后才更新工作流。

## 复测

按[兼容性测试](compatibility.md)准备隔离副本。重新运行 `scripts/compat/stage.py` 并重启隔离服务，使夹具包含搜索和推荐接口。只用于本机 18189 测试服务，勿指向日常服务。脚本检查原版源码摘要，测试仅提交仓库中的单层模型校准图。

```powershell
node scripts/compat/lora-completion.mjs target/reference/autocomplete.js target/reference/utils.js
$env:BETTER_CUI_COMPAT_SERVER = 'http://127.0.0.1:18189'
cargo test --release --locked --offline --features metrics lora_completion_plugin -- --ignored --nocapture --test-threads=1
```

隔离服务从固定版本提取了原版路径匹配、查询和权重读取方法，模型索引用八个合成文件代替。实际插件的管理页、登录环境和用户模型库未参与测试。沿用筛选只验证了查询参数，尚未核对完整管理页的筛选结果。暂未接入浏览器悬浮卡片、旧版短名模式或按用户偏好切换分隔符。

## 本轮结果

- 原版 JS 与 Rust 共享 15 组输入，分词、匹配、插入文字和光标位置均一致。原版浏览器代码见[自动补全实现](https://github.com/willmiao/ComfyUI-Lora-Manager/blob/6d3f82976fd140499bcb000a3c078dbd31d98898/web/comfyui/autocomplete.js)。
- `Studio/蓝色 #2` 用鼠标选择，模型和 CLIP 分别取 −0.5、0.35，撤销还原原文档。按 Ctrl+End 到末尾后输入 `Paper -light -graphite`，按 Tab 选择 Ink，取得 0.625 和 −0.25。禁用项仍在列表第二位。模型基准输出 8.75，合成补丁增量 4 × 0.625，结果为 11.2500。独立 CLIP 参数核对到执行图，本次单层模型不计算 CLIP。
- 1440 × 900 离屏 CPU 绘制连续输入、等待查询、展示候选、按 Tab、回填推荐值的过程。六轮共 255 次 DXGI 采样，前端进程本地和非本地显存峰值均为 0 B。另测三轮离线候选的原生隐藏窗口呈现。结果仅覆盖测试的进程和采样时刻，桌面合成器和后端模型进程另计。见[原始读数和版本摘要](lora-online-test.txt)。

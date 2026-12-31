# Impact 遮罩与 WeiLin 提示词

## 操作

用文件菜单打开 [impact.json](../examples/impact.json)。双击左上角的「分支序号」，把数值设为 1 或 2，固定生成策略。连接装有相应插件的 ComfyUI 后按 Ctrl+Enter。第一路显示整幅白色遮罩，第二路显示黑底矩形。两路都经过分割、合并和遮罩转图像。下图读取 Rust 从测试后端收到的第二路预览，复用相同像素在 CPU 上重新绘制。

![第二路遮罩](impact.png)

开关会在接入一路后增加下一路。删除中间连接时，后续端口、标签和目标槽号一起前移。序号和选择模式可以外接，已连接时画布显示来源，保留本地备用值。断开最后一路后，Rust 将本地选择的下限保持为 1，符合后端的最小值。原版此次测试中曾变为 0。

[weilin.json](../examples/weilin.json) 需要 WeiLin 和提供 ShowText 的插件。点击节点正文即可编辑。在「属性」中展开「已保存的提示词标签」，点击可见标签可追加到普通正文。原始标签、翻译、模板和按钮占位随文档保存。结构化正文或已接线的内容只展示标签，避免破坏 JSON 或覆盖上游输入。只解析至多 256 KiB 的标签记录，最多查看前 512 项，不截断保存数据。没有实现词库检索、在线翻译、LoRA 堆和随机模板服务。

![普通提示词与结构化提示词](weilin.png)

## 验证范围

- [Impact Pack 8.28.2](https://api.comfy.org/nodes/comfyui-impact-pack/versions/8.28.2) 的 ImpactSwitch、MaskToSEGS 和 SegsToCombinedMask 使用隔离服务中提取的执行函数。两张 160 × 96 的遮罩逐像素核对，矩形左上角为 (28, 16)，宽 60、高 42。Rust 输出同时与解析几何预期、浏览器请求后取得的图像比对。
- [WeiLin 0.0.72](https://api.comfy.org/nodes/weilin-comfyui-tools/versions/0.0.72) 在不加载 CLIP 的情况下实际执行两级提示词拼接。普通正文接入 JSON 正文，返回 `morning light, misty forest`。中文浏览器的编辑器按钮会以空串或 null 出现在请求中。英文界面的不同按钮名未验证。
- SAMLoader、SAMDetectorCombined、ImpactSimpleDetectorSEGS、DetailerForEachAutoRetry 和 [UltralyticsDetectorProvider](https://github.com/ltdrdata/ComfyUI-Impact-Subpack/blob/b4bf952cde06df01eb3deff27d6dc6a9fc9d464a/modules/subpack_nodes.py) 只比对声明、槽序与新建默认值。测试服务没有检测模型，禁止执行这五类节点。仅靠目录编译成功不能证明模型可以加载。
- 原版未接控制端口的开关在一次重存后，第二路遮罩被错误接入 select。复现时可在示例副本断开 select 和 sel_mode，原版保存并重开后检查 input2。Impact 依赖调用栈识别加载阶段，对照页将 V8 的堆栈深度设为 100。正式对照让两个控制端口都接线。原版 WeiLin 重定义节点 id 会令两节点加载卡住，提示词对照页仅在内存里跳过该钩子。九类新建控件及六次开关状态对照页没有移除任何钩子。Rust 不加载浏览器脚本。
- 真实用户文件仅用来读取结构、检查参数和子图边界、在内存里编辑撤销、显示窗口和编译。没有向服务提交文件内容或用户模型任务。

## 重跑

使用已有的隔离 ComfyUI 测试环境。执行以下准备脚本会下载校验过的固定版本文件，并在 `target/comfy-test/custom_nodes/better_impact_fixture` 生成测试插件。启动测试服务时将 `better_impact_fixture` 加入白名单，同时保留提供 ShowText 的测试插件及其他已有测试依赖。只使用独立端口 18189，浏览器对照会释放该测试服务的执行缓存。

```powershell
python -B -X utf8 scripts/compat/stage_impact.py
# 启动隔离服务后执行
$env:BETTER_CUI_TEST_SERVER = 'http://127.0.0.1:18189'
cargo test --release --locked impact_ -- --include-ignored --test-threads=1 --nocapture
cargo build --release --locked
.\target\test-venv\Scripts\python.exe -B -X utf8 scripts/compat/impact.py
```

全量回归可给 `scripts/verify.ps1` 加上 `-Impact`。浏览器脚本依赖上一步 Rust 测试生成的四份临时基准。见[本轮结果](impact-test.txt)。

# 循环视频与音频时间线

![Rust 窗口展示 4 帧首尾插帧、输出帧率和首张控制帧](loop-video.png)

## 循环视频

打开[示例](../examples/loop-video.json)，连接已安装 [MiniMax H3 Loop](https://github.com/pxl-pshr/ComfyUI-MiniMaxH3-Loop/tree/e18b1de3d41f5dd8f4ad5fcdc50a72264d2746e6) 与 RIFE 4.9 的 ComfyUI。示例使用两张色卡，可在属性面板调整倍率、循环次数和帧率。

- **Loop Interpolate** 会计算末帧到首帧的过渡，移除重复首帧。两帧输入、两倍倍率、24 fps 会得到 4 帧和 48 fps。三倍时为 6 帧和 72 fps。输出帧率已接线供预览查看。普通 RIFE 节点的末帧规则不同。
- **循环控制视频** 的属性显示周期、时长、含填充的总帧数和第一张有效帧索引。示例的长度为 22，填充为 1。周期有 17 帧，左右各填充 17 帧，含尾段共 56 帧。示例取索引 17，与蓝色起始帧核对。接线提供参数时不会用本地备用值推算。
- **参考素材** 的视频和伴音按端口尾号配对。仅连接第二段视频时也能直接接上第二段伴音。断开前一段不会把后续伴音移到错误的视频。独立音频排在最后。属性中可复制按当前连线推算的引用标记，未配对的伴音会给出提示。旁路或运行时空输入可能改变实际顺序。
- **环绕采样** 的旧文档只有 pad_clips 和 views。目标服务支持 rotate 时按目录读取默认值。离线按上述固定版本呈现。只打开和显示不会改写原始控件数组。双视角时提示该版本与 Fun ControlNet 的限制。

## 音频时间线

本机一份 MMAudioTimelineSampler 文件的帧率位置存了另一段文字，生成策略位置存了小数。根据该文件的端口和具名表识别六个保存字段。支持画布多行编辑、输入法、粘贴、撤销和属性里的时段统计。[时段编辑器](timeline-recovery.md#编辑音频时段)可以增删、复制、拆分时段及编辑续行。统计时间范围时只认以 `0-12:` 这类数字区间开头的行，不改变续行、标点或正文。超过 256 KiB 的长文本跳过统计。

遇到已识别的异常布局时，属性面板可以[比较两份稿件并恢复正文](timeline-recovery.md)。选择现稿或旧稿后另一份非空文字保存在普通便签中。修复只将无效的备用帧率改为 24、无效的生成策略改为固定，保留上游接线、种子、步数与 CFG。若项目要求其他备用帧率，可在属性中调整。Ctrl+Z 一次恢复原始文档。检测到异常时先阻止这类节点的提交。未自动修改本机文件。

[文件标注的公开 MMAudio 版本](https://github.com/kijai/ComfyUI-MMAudio/blob/8eaeb72edc3aaf2059b57f2d96a1f6f689f19ae2/nodes.py)没有注册该时间线和原片混流节点。尚未验证用户定制版的执行逻辑。离线编辑声明只在编辑器中使用。

## 复测与边界

[本轮验证记录](loop-video-test.txt)包含完整测试计数、七份浏览器对照、窗口显存与清理后的程序校验。测试后端使用固定版本的 Loop 插件原代码和 ComfyUI 自带的参考节点。实际执行了 RIFE 4.9 插帧和控制视频构造。参考输入用可记录顺序的测试编码器。环绕采样通过校准模型挂载插件包装器，用恒等预测及确定性替代解码器核对两组 34 帧和静音采样点数。尚未测试完整 H3 权重、真实 VAE、Fun ControlNet 或生成音频的质量。

已有隔离环境中，执行准备脚本生成测试插件。重新启动 18189 测试服务时在原有白名单中加入 `better_loop_fixture`，同时保留 `better_cui_fixture`、`better_rife_fixture` 和本地 RIFE 4.9 权重。测试只提交仓库合成例图。浏览器对照会清理隔离服务的执行缓存。

```powershell
python -B -X utf8 scripts/compat/stage_loop.py
# 隔离服务就绪后
$env:BETTER_CUI_TEST_SERVER = 'http://127.0.0.1:18189'
cargo test --release --locked loop_video_ -- --include-ignored --test-threads=1 --nocapture
cargo build --release --locked
.\target\test-venv\Scripts\python.exe -B -X utf8 scripts/compat/loop_video.py
cargo run --release --locked --features metrics -- --loop-smoke --server http://127.0.0.1:18189 --probe
cargo build --release --locked
```

全量脚本可加 `-LoopVideo` 运行 Rust 回归和可选的显存测量。单独运行浏览器对照之前需要先运行 Rust 测试，生成短期使用的对照数据。

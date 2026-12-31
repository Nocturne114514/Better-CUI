# 在画布上切换下拉选项

![缩放算法节点显示可用的左右箭头](choices.png)

打开[缩放示例](../examples/choices.json)，连接带有 `ImageScaleBy` 的 ComfyUI 或加载对应的 `/object_info` 目录。右上节点的 `upscale_method` 初始为 `bilinear`。在本次测试目录下，点左侧变为 `nearest-exact`，点右侧返回 `bilinear`。点击运行即可查看半尺寸预览。示例不需要模型权重。

- 单击参数行中间直接展开候选。上下键移动，回车或单击确认，Esc 或点外部取消。超过 24 项时自动显示搜索框，搜索时忽略大小写。Ctrl+Z 可撤销已确认的修改。
- 箭头在首尾停住。缺失的模型和旧版插件枚举保留原值，箭头不可切换，点中间明确选择后才替换。可用项由当前目录决定。离线时只使用可识别的内置声明，不猜测模型文件。
- 已由连线控制的输入保留断线后的备用值。切换动态分支或视频格式若会破坏已有连线，编辑会被拒绝，工作流及撤销记录保持不变。
- 种子生成策略按原版前端的 `fixed`、`increment`、`decrement`、`randomize` 排列。选择策略不会立即执行生成。插件的专用面板和多选数据不使用单选箭头。

## 复测

在项目根目录执行。浏览器对照需要 Playwright、本机 Edge 和项目的 18189 隔离服务。下列命令中的 `--execute-gradient` 仅向隔离服务提交内置缩放示例三次，比较修改前、Rust 修改后和原版修改后的 RGB 数据。去掉此参数即可只比较编辑、导出和重开。带采样器的用例只构造执行图。

```powershell
cargo test --release --locked -- app::choice_tests --nocapture
python -B -X utf8 scripts/compat/numeric_widgets.py --choices --execute-gradient
```

`choice_local_graphs` 需要设置 `BETTER_CUI_TEXT_WORKFLOWS` 指向本机工作流目录，可设置 `BETTER_CUI_TEST_SERVER` 读取隔离后端的节点声明。只在内存副本中逐个切换并撤销。详见[验收记录](choices-test.txt)。


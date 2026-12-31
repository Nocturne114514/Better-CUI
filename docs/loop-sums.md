# 循环节点与列表预览

打开[逐项累加](../examples/loop-sums.json)后连接后端。画布分为上下两组，右上角的说明便签只供阅读。运行这个示例无需加载模型。

![步进循环生成整数列表，逐项循环显示前缀和](loop-sums.png)

## 如何核对结果

1. 按 Ctrl+Enter。上方的步进循环从 2 开始，每轮加 3，在到达 9 之前结束。第一个 EndLoop 收集三个值，右侧预览显示 2、5、8。
2. 下方 StartLoop 的 `mode.list` 接收上一组输出。初值为 0，每轮把当前列表项和上一轮的结果相加。第二个 EndLoop 将和送到 `next_iteration_value`。最终预览显示 2、7、15。
3. 关闭下方「收集每轮的和」里的 `accumulate`，只运行右侧「累计结果」分支。此时应只返回最后一项 15。Ctrl+Z 可撤销开关变更。重跑部分输出后，其他分支的预览可能来自上次运行。

## 接线与编辑

| 模式 | 参数 | 行为 |
| --- | --- | --- |
| simple | num_iterations | 从 0 开始，按指定次数循环 |
| For | start_iteration_index、max_iteration、step | 设起点、上限和步长，不含上限 |
| List | mode.list | 从上游接收列表，每轮从 list_item 取得一项 |

列表输出以九宫格表示。列表项和跨轮传递值分开推断类型。修改列表输入不会覆盖初值或另一个分支的接线。切换模式会保留仍然适用的参数和连线。如果即将移除的输入已接线，请先断开它。重新接入的类型与下游不兼容时，程序拒绝这次接线。已连接的布尔控件保留本地备用值。

## 验证

先按[隔离服务说明](compatibility.md)启动本机 CPU 后端。运行脚本只向该服务提交合成图。单列表对照还使用隔离目录的 TextToList。示例文件本身没有这个依赖。

```powershell
cargo build --release --locked --offline
.\target\test-venv\Scripts\python.exe -B -X utf8 scripts/compat/loops.py
$env:BETTER_CUI_TEST_SERVER = "http://127.0.0.1:18189"
cargo test --release --locked --offline --features metrics -- loop_ports --include-ignored --test-threads=1 --nocapture
```

[原版与 Rust 对照脚本](../scripts/compat/loops.py)检查三种模式的累积和末项结果，两种前端分别重开对方的文件。原生窗口测试使用项目内置的整数示例，核对队列、历史输出和分支预览。这里的结果覆盖上述模式与样例，嵌套循环、提前终止和自定义循环扩展仍需要独立验证。[测试记录](loop-sums-test.txt)

### 隐藏窗口回放

在 2160 × 1350 的隐藏窗口中打开节点属性，每次回放 12 秒。下表统计相邻帧间隔，包含后台构建争用资源时的结果。回放不提交任务，后端执行和预览正确性由上面的原生窗口测试单独验证。

| 场景 | 采样次数 | P95 | 最大间隔 | 超过 16.67 毫秒的次数 |
| --- | ---: | ---: | ---: | ---: |
| TextToList | 3,828 | 3.92 ms | 39.42 ms | 3 |
| 逐项累加，同时构建及测试 | 1,719 | 13.23 ms | 120.33 ms | 37 |
| 逐项累加，停止构建及测试后 | 3,763 | 4.44 ms | 16.90 ms | 1 |

三轮采样中前端进程的本地和非本地显存峰值均为 0 字节。采样范围不含桌面合成、模型后端或两次采样之间的瞬时分配。

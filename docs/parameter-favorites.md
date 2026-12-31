# 在一处编辑根图与子图的常用参数

打开[收藏示例](../examples/parameter-favorites.json)，点击「属性 → 收藏」。其中两行都叫 `height`。蓝色标题标明所属节点，根图的「纯色底图」高度为 320，子图的「缩放」高度为 256。改动后者，再点「定位」进入子图，即可在源节点上核对修改。

![左侧为画布，右侧按收藏顺序列出根图和子图里的四个参数](parameter-favorites.png)

## 操作

- 在「已选」或「全部节点」中点参数名称左侧的星标。再次点星标或在「收藏」中点「移除」即可取消收藏，节点的值保持不变。
- 拖动蓝色标题调整顺序。点「查找参数」可按字段名、标签、控件类型或当前值筛选。收藏查找不匹配节点标题，清空关键词后可重新排序。
- 修改、增删和排序都支持撤销。先离开输入框，再按 Ctrl+Z。用 Ctrl+S 将收藏与工作流一起保存。
- 子图收藏指向共享定义。多个实例引用相同定义时，修改会影响这些实例。需要单独控制实例时，在父图编辑该实例已提升的参数。

支持普通文本、数字、开关与选项。已接线的备用值、隐藏参数和需要专用编辑器的复合控件不在收藏中编辑。缺少对应节点、字段或定义时，原始记录会保留，补齐后可以重新解析。原版前端可能会清理失效记录。

## 原版往返检查

在本机隔离的 ComfyUI 前端 1.58.5 中，用原版收藏功能向合成工作流写入四项。Rust 读取后，在子图高度输入框中将 256 改为 384，调整顺序，移除根图高度并加入批次数。第二个独立的 Edge 上下文重新打开结果，核对四项的次序、值和执行图中的根图、子图高度。修改前后，Rust 和原版生成的两张执行图共 8 个节点，类型和全部输入一致。调用 `graphToPrompt` 只生成请求数据，未向队列提交任务。

原版使用 `extra.favoritedWidgets.favorites`。子图收藏以定义 UUID 和节点编号定位，执行图使用实例路径。示例中的缩放节点在执行图里是 `2:6`。直接把这个编号存进收藏会找不到节点。旧版 `nodeId` 按根图读取。测试脚本先在浏览器中做 JSON 序列化，避免浏览器自动化工具把缺省属性转成空值。

## 复测

从项目根目录执行。截图与常规测试可离线运行。

```powershell
.\target\release\Better-CUI.exe examples\parameter-favorites.json --inspect-favorites
.\target\release\Better-CUI.exe examples\parameter-favorites.json --inspect-favorites --inspect-filter height --render target\heights.png
cargo test --release --locked --offline --features metrics app::sections::favorites:: -- --test-threads=1
```

运行原版对照需在本机 18189 端口启动隔离服务，并在测试环境安装 Playwright 和本机 Edge。最后一条命令使用带 `metrics` 功能构建的程序和离线节点目录快照。

```powershell
.\target\test-venv\Scripts\python.exe -B scripts\compat\parameter_favorites.py
cargo build --release --locked --offline --features metrics
.\target\release\Better-CUI.exe examples\parameter-favorites.json --catalog target\filmqa-info.json --inspect-favorites --probe --hidden
```

## 实测结果

本地 17 份工作流的内存副本共 28 张画布，每张加一条收藏，其中 11 条来自子图。回到根图后，28 条都能按原节点和字段找到。逐项撤销后文档与原件一致，源文件摘要不变。使用 1,176 种节点的快照，改动前后编译报告相同。默认回归 618 项通过，92 项按配置跳过。另有 19 项专项测试和 1 项浏览器往返通过，两组与默认回归存在重合。

使用合成示例和隔离服务的离线目录，2160 × 1350 隐藏窗口，每轮 12 秒。正式版与测量版导出的 PNG 文件完全一致。

| 场景 | 前端进程显存采样次数 | P95 帧间隔 | 最长帧间隔 |
| --- | ---: | ---: | ---: |
| 收藏页四项 | 4,863 | 3.08 ms | 11.27 ms |
| 搜索 height 两项 | 6,097 | 2.81 ms | 10.29 ms |
| 单节点星标 | 6,171 | 2.77 ms | 9.20 ms |

共 17,131 次 DXGI 采样，前端进程本地与非本地显存峰值均为 0 B。统计范围限于这三个场景，不包含桌面合成、浏览器或后端模型。参见[测试记录与二进制摘要](parameter-favorites-test.txt)。

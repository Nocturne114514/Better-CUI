# 缺失节点与离线检查

![合成样例中的两种启用类型、一种旁路和一种禁用类型](missing.png)

提交后的[节点错误](failures.md)可定位到具体子图实例，包含后端校验和执行时返回的错误。

模型选项缺失或换机后相对路径不同，可以[检查模型路径](model-paths.md)。该检查按加载器核对文件名，不能补装插件。

## 在画布中定位

连接后端或打开离线节点目录后，点击底栏的缺失或不兼容计数，或按 **Ctrl+Shift+F**。红色标题表示当前目录不认识该类型。可以搜索插件标识、版本、节点类型、图名、状态和精确编号，例如 `demo-colors #2`。用方向键选择，按 Enter 跳转，按 Esc 返回。重新连接或刷新节点会重新检查原图，标色不会写入文件。

| 状态 | 含义 |
| --- | --- |
| 阻止提交 | 节点位于至少一条已启用的实例路径上，当前 Rust 编译器需要该类型 |
| 版本不兼容 | 检查[图库随机模式](board.md)所需控件以及[旧版音频时间线](loop-video.md)的帧率和生成策略。后端已注册同名节点时单独计数 |
| 已禁用、已旁路 | 节点本身的 mode 为 2 或 4。旁路的连线仍需能解析 |
| 未启用子图 | 节点本身正常，但从主图出发没有启用的实例引用这份定义 |

共享子图只列出一份定义。查找跨图跳转时进入共享定义，不猜测属于哪一个实例。已支持的前端专用类型、子图实例不会报缺失。其他扩展可能只在浏览器注册，不能仅凭此列表推断未安装某个 Python 包。插件来源来自文件中的 `cnr_id`、`aux_id` 和 `ver`，只作排查提示。程序不会自动下载安装。

[时间线错位](timeline-recovery.md)与后端是否注册该节点分别判断。搜索「帧率」可以定位这类问题。批量检查中的 `timeline_audit` 独立计数，包含未启用定义里的异常，不与下方按文件互斥分类的结果相加。

## 检查升级规则

通过「文件 → 升级旧节点…」读取所连后端的升级规则。可以迁移已声明替代类型的旧节点，包括原类型仍可使用的节点。请核对映射后再决定是否更新。详见[使用与测试](upgrades.md)。

## 离线复查

在装有对应插件的机器上点「连接后端」，再用「文件 → 另存节点目录…」选择新的 JSON 路径。程序保存当前已读取的节点声明，不会覆盖同名文件。更新插件后应先刷新。也可将可信 ComfyUI 的 `/object_info` 响应保存为 UTF-8 JSON。快照可能包含模型和输入文件名，建议放在本地的 `target` 下，避开批量检查的工作流目录。仅保存服务器的返回数据，无需上传工作流。以下命令在项目根目录运行，生成文件须使用新路径。

```powershell
$exe = '.\target\release\Better-CUI.exe'
$base = 'http://127.0.0.1:8188'
$info = 'target\object_info.json'
if (!(Test-Path $info)) {
    Invoke-WebRequest -Uri "$base/object_info" -OutFile $info
}
& $exe examples/gradient.json --check --catalog $info
& $exe scripts/compat/missing.json --missing --render target/diagnosis.png --catalog $info
& $exe --audit 'D:\ComfyUI\user\default\workflows' --check --catalog $info
```

## 桌面窗口离线编辑

![离线窗口在第二个标签中打开 API 图片，左下角显示离线目录](catalog.png)

先保存需要保留的预览和文本输出。点「文件 → 打开离线节点目录…」导入快照，或直接运行下面的命令。

```powershell
& $exe examples/gradient.json --catalog $info --tab examples/api/gradient.png
& $exe scripts/compat/missing.json --catalog $info --missing
```

- 整个窗口共用一份目录。切换时清空各标签的输入、预览、文本结果和旧任务面板，保留文档、未保存的编辑、视口及撤销历史。运行中请等任务结束再切换。
- 底栏显示「离线目录」时，可以按插件声明搜索节点、编辑控件、检查缺失类型、只接上预览、查看本地媒体、[恢复](api-import.md)及[导出 API](api-draft.md)。本地遮罩可导出 PNG。上传、运行、模型库、任务历史、远程图库和输入缩略图暂停使用。
- 点「连接后端」只会弹出地址确认框。确认后按实际服务重新读取目录。启动时 `--catalog` 不能与 `--server` 或自动联网的选项组合。目录文件最多 128 MiB，支持带 UTF-8 BOM 的 JSON。命令行读取失败会退出，菜单打开失败会保留原目录。
- 快照仅包含声明和当时的选项，不能提供插件代码、模型或原版浏览器扩展的交互逻辑。重新连接后请核对节点版本和选项再运行。快照仅由用户主动保存，清理预览缓存不会删除这些文件。

早期[离线目录验证](catalog-test.txt)使用了 1,170 种节点。下方输入顺序测试使用 1,176 种节点。

## 恢复被排序的输入字段

工作流把很多控件值保存为数组。若目录被其他工具按键名排序，数组的第一个数字可能从「宽度」变成「批量」。Better-CUI 读取在线目录和离线快照时，按 `input_order` 依次处理必需、可选输入，再按目录顺序追加未列出的字段。只能接线的端口不占控件值。已有节点的连线编号保持原样，新建节点先放数据口，再放控件口。

例如[渐变示例](../examples/gradient.json)的 1 号节点存着 `[768, 512, 1, 1645127]`。用同一份节点目录做对照，只有键顺序不同。

| 读取方式 | 宽 | 高 | 批量 | 颜色 |
| --- | ---: | ---: | ---: | ---: |
| 原始目录 | 768 | 512 | 1 | 1645127 |
| 修复前，按字母排序的目录 | 1645127 | 1 | 768 | 512 |
| 修复后，按字母排序的目录 | 768 | 512 | 1 | 1645127 |

旧目录若没有 `input_order`，请尽量直接保存原始响应。部分动态下拉框只给出子字段字典，例如 `TextGenerate` 的 `sampling_mode`。若子字段没有顺序声明，程序会核对已有节点保存的完整控件端口，用它们恢复同层字段的次序。遇到重复、残缺或不匹配的端口时，沿用该分支的目录顺序。若原始顺序已经丢失，请重新连接匹配版本的后端确认数值。

[浏览器对照脚本](../scripts/compat/input_order.py)在隔离服务的原版前端加载排序后的目录，分别导出源图和浏览器重存图，再让浏览器重开从 API 恢复的画布。子图展开后的实例 ID 按[导入规则](api-import.md)转换，逐项核对节点、输入和上游端口。[测试记录](input-order-test.txt)

```powershell
# 启动 18189 隔离服务后，以项目目录为当前目录执行
$env:BETTER_CUI_TEST_SERVER = 'http://127.0.0.1:18189'
# 可选设置 BETTER_CUI_TEXT_WORKFLOWS 为本机工作流目录，仅在内存中编译
cargo test --release --locked --features metrics -- input_order --include-ignored --nocapture --test-threads=1
.\target\test-venv\Scripts\python.exe -B scripts/compat/input_order.py
# 添加 --workflows 'D:\ComfyUI\user\default\workflows' 可在本机比对各主图和子图画面
```

## 验证结果

隔离服务包含 1,106 个节点类型。没有向它提交本机工作流。17 份文件共 28 张图、495 个节点、541 条连线，全部通过回读与离屏绘制。在线和快照模式的批量报告逐字节相同。以下分类互斥，优先报告启用但未注册的类型。一份文件可能还有未检出的输入或连线问题。

| 批量报告字段 | 文件数 |
| --- | ---: |
| `compiled` 本地编译通过 | 1 |
| `blocked` 启用路径上有缺失类型 | 15 |
| `no_output` 缺少启用的输出且没有缺失的启用类型 | 1 |
| `other_errors` 其余编译失败 | 0 |

缺少的 61 种类型中，50 种至少一次出现在启用路径上，11 种仅出现在其他位置。这些数字只描述隔离服务。实际后端的插件、模型和任务结果仍需单独验证。

- [合成样例](../scripts/compat/missing.json)故意引用四种未注册的类型。原版浏览器注册表同样缺少这四种。用原版重存后逐项核对编号、类型、状态、属性和控件值。Rust 对两份文件都找出两种阻止提交的类型，编译以非零退出码结束。
- 在线和快照两种方式导出的渐变示例 API JSON 逐字节相同。另验证错误格式和同时指定两种目录来源会被拒绝。
- 调试版修复了 CPU 光栅器读取纹理增量后未清空记录导致的析构断言。普通绘制和独立像素对照均在完成使用后清空，纯事件测试显式丢弃增量。
- 原生窗口在 2160×1350 下平移缩放合成画布，显示缺失节点窗口 12 秒。2,807 次采样的本地和非本地显存使用峰值均为 0 B，P95 帧间隔 6.24 毫秒。该结果限于本次前端进程各硬件适配器节点 0 的采样，未覆盖采样间隔、桌面合成器、模型后端或其他机器。详见[测试输出](missing-test.txt)。

```powershell
# 隔离测试服务，启动及依赖步骤见 vhs.md
cargo run --release --locked --features metrics -- scripts/compat/missing.json --missing --probe --server http://127.0.0.1:18189
cargo build --release --locked
.\target\test-venv\Scripts\python.exe -X utf8 scripts/compat/compare.py
```


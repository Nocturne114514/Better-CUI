# Better-CUI Windows 集成版交接手册

本次交付以 [Sukabing/Better-CUI 的公开快照](https://github.com/Sukabing/Better-CUI/commit/4762fa0f07799dceb81fbcfaf41167e010e2be20) 为基础。在 [codex/integration](https://github.com/Nocturne114514/Better-CUI/tree/codex/integration) 上汇集下方 15 个独立 PR。功能集成提交为 `1ef9726`，`9721308` 另行修复调试模式的纹理测试清理。该分支供联调和复测，合入上游的进度以各 PR 页面为准。

## 运行与回退

1. 在 Windows x64 上解压整个发行包，启动 `Better-CUI.exe`。打开内置渐变图即可离线检查画布和控件。程序包不含 ComfyUI 服务、模型、第三方节点或 FFmpeg。
2. 需要实际运行时，先确认已安装工作流所需的后端节点和模型。在「文件 → 后端地址」设置服务，默认值为 `http://127.0.0.1:8188`。先用工作流副本检查缺失节点、模型和输出路径，再提交无模型渐变图确认预览和任务历史。
3. 用 `Get-FileHash .\Better-CUI.exe -Algorithm SHA256` 与包内 `build-info.txt` 核对。若要回退，保留工作流副本，关闭程序后从上一版独立目录启动。此前的集成代码位于 `9610eef`，可以用 `git worktree add --detach ../Better-CUI-previous 9610eef` 单独构建。

## 变更索引

| 上游 PR | 功能与复测入口 |
| --- | --- |
| [#1](https://github.com/Sukabing/Better-CUI/pull/1) | [HTTPS 和 WSS](https.md) 支持证书校验、代理路径和历史轮询回退 |
| [#2](https://github.com/Sukabing/Better-CUI/pull/2) | [任务历史](job-history.md)支持按 ID 删除和二次确认清空。共享后端会影响其他客户端 |
| [#3](https://github.com/Sukabing/Better-CUI/pull/3) | [媒体混流](mux.md)可导出 MP4 和 MKV，需要 FFmpeg |
| [#4](https://github.com/Sukabing/Better-CUI/pull/4) | 修复媒体进度边界、外置构建目录、OpenH264 汇编检测和 Rust 1.101 检查 |
| [#5](https://github.com/Sukabing/Better-CUI/pull/5) | [共用参数](primitive.md)可经旧式 Reroute 同步到多个分支 |
| [#6](https://github.com/Sukabing/Better-CUI/pull/6) | [命名引线](clipboard.md)在复制、剪切和粘贴时处理重名及外部引用 |
| [#7](https://github.com/Sukabing/Better-CUI/pull/7) | [高分屏画布](viewport.md)调整密集长线的像素预算 |
| [#8](https://github.com/Sukabing/Better-CUI/pull/8) | 优化密集长线的 CPU 混色和线程数，保留逐像素对照 |
| [#9](https://github.com/Sukabing/Better-CUI/pull/9) | [VHS 加载器](vhs.md)兼容四类视频来源、旧尺寸、路径和 FFmpeg 小数值 |
| [#10](https://github.com/Sukabing/Better-CUI/pull/10) | [rgthree Power LoRA](rgthree-power-lora.md)支持单权重、双权重、零起点 API 键和输入连线校验 |
| [#11](https://github.com/Sukabing/Better-CUI/pull/11) | [rgthree Reroute](rgthree-reroute.md)保留画布节点，向后端导出时解析实际来源 |
| [#12](https://github.com/Sukabing/Better-CUI/pull/12) | 增大 Windows MSVC 未优化调试程序的主线程栈，加入[启动检查](../scripts/check-debug-startup.ps1) |
| [#13](https://github.com/Sukabing/Better-CUI/pull/13) | 加快 CPU 纹理整行写入，保留 RGBA、BGRA 和局部写入顺序 |
| [#14](https://github.com/Sukabing/Better-CUI/pull/14) | [大图检查与导出](graph-compile.md)按图建立节点和连线索引，按实例解析输入 |
| [#15](https://github.com/Sukabing/Better-CUI/pull/15) | [VHS 批次管理器](vhs-batch.md)保留隐藏计数，只在后端确认后递增，避免复用历史续批标记 |

## 从源码复现

使用 Windows x64、Rust 1.101、MSVC 2022 C++ 桌面工具、Windows SDK 和 NASM。安装 NASM 后可省略 `-FetchNasm`。请在各工作树分别使用独立的 Cargo 目标和构建目录。诊断构建带 `metrics` 功能，会占用同名输出路径。交付时用普通构建重新生成。

```powershell
git clone --branch codex/integration https://github.com/Nocturne114514/Better-CUI.git
Set-Location Better-CUI
git status --short --branch
cargo fmt --all -- --check
cargo clippy --locked --all-targets --all-features -- -D warnings
$env:BETTER_CUI_INTERNAL_ONLY = '1'
cargo test --locked -- --test-threads=2
Remove-Item -LiteralPath Env:BETTER_CUI_INTERNAL_ONLY
cargo build --locked
pwsh -NoProfile -File .\scripts\check-debug-startup.ps1
pwsh -NoProfile -File .\scripts\build-video.ps1 -FetchNasm
.\target\release\Better-CUI.exe --help
```

以发布标签或包内提交号检出确切版本。若设置了 `CARGO_TARGET_DIR`，将最后一条命令的 `target` 换成对应路径。真实后端测试会创建合成任务，按[隔离测试说明](compatibility.md)准备专用实例。历史清理测试只应操作此次生成的记录。

## 已核验的范围

- 在隔离的 ComfyUI 0.45.0 CPU 实例上，750 类节点目录快照往返一致。KJNodes 动态输入、rgthree Seed、VHS 上传和重新编码的专项测试通过。另行检查了 HTTPS、混流和按 ID 删除合成历史。
- VideoHelperSuite 随附的 8 份样例均完成 API 导出、导入和再导出，涉及 28 个节点和 27 条连接。另用 5 张合成色块单次提交，后端分 2、2、1 帧续批，最终仅生成一个 96 × 64、4 fps、5 帧的 H.264 视频。解码核对了每帧颜色和顺序。
- 带两个 rgthree 分线节点的 8 节点画布导出为 6 个执行节点。隔离后端返回的 PNG 元数据保留完整画布，393216 个像素与渐变参照一致。
- 同机发行构建、三轮交替测量，5000 节点整图检查与导出中位耗时从 1263 ms 降至 286 ms，指定 50 节点分支从 249 ms 降至 176 ms。对应 API 文件逐字节一致。2881 × 1641 的整层纹理更新中位耗时从 9.45 ms 降至 3.87 ms。该项只测拷贝，不代表整窗帧率。

## 未完成项与排查顺序

1. **VHS 续批显示**。服务端可为每一批分配新任务 ID。客户端仍按首次 ID 跟踪，首批结束时可能提前显示完成。先在任务历史确认最后一个 `gifs` 输出，避免重复提交。后续可在 `src/backend.rs` 的 `execute_filtered` 识别已连批次管理器的 `unfinished_batch`，用本次唯一客户端标识、执行图和输出目标核验后续任务。不得再次入队或重复推进种子。
2. **模型与脚本控件**。Power LoRA 已验证控件编辑、导入导出与坏线拦截。极旧插件会忽略第二权重。尚需在安装对应插件与获准模型的后端核验真实推理和原版重新打开后的画布。
3. **窗口性能与设备**。按[验收记录](validation.md)复测密集长线的帧间隔、混合 DPI、可见窗口下的 4K 音画同步、触控和数位笔。不同分辨率、负载与驱动下的结果需分开记录。
4. **维护**。先检查各 PR 的评审与上游变更。修改已有功能时更新原分支。重建集成分支时留意 `src/api_import.rs` 中 Power LoRA 和 VHS 各自的恢复逻辑、`src/ui_tests.rs` 的混流与批次测试注册，以及大图索引的作用域接口。

项目自有代码遵循 [GPL-3.0-only](../LICENSE)。依赖和随附组件见[第三方声明](../THIRD_PARTY.md)。

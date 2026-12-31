# 画布预览的批量采样

平移和缩放画布时，预览图上的每个目标像素一般需要读取四个源像素，计算双线性插值，再与画布背景混合。现在 [CPU 扫描线](../vendor/hdrshot-egui-backend/src/raster/image_row.rs)在支持 AVX2 的 x86-64 机器上一次计算八个目标像素。同一批中的每一项读取自己的四个源像素，可以跨过源列、倒序采样或反复读取同一列。没有增加图像缓存或 GPU 资源。

- 水平坐标仍然逐次累加。换成起点加序号乘步长会改变长行右端的舍入。逐批计算列号并将左右两列各自限制在源行内。单列纹理也能安全处理。
- 红、绿、蓝、透明度四个通道分别计算。先按左上、左下、右上、右下的顺序累加，再量化为 8 位色阶，随后复用[预乘透明混合](../vendor/hdrshot-egui-backend/src/color/avx2.rs)。纹理原点的特殊颜色单独处理。编译时检查所有 256 个色阶的归一化和还原。
- 每行只处理完整的八像素块。行尾、超出坐标范围的片段和不支持 AVX2 的机器使用通用实现。只走白色顶点、线性过滤、边缘钳制的水平纹理路径，沿用[原来的分带和裁剪规则](texture-span.md)。原图查看器有[独立的合成路径](blit.md)。

## 同机交替复测

Windows x64，release，150% DPI。两个二进制使用同一套[固定轨迹](../src/native/texture_checks.rs)。A 是改动前的光栅器，B 是本次实现。按 A、B、B、A、B、A、A、B 的顺序运行。每次每种画面测 28 帧，前 4 帧只预热并校验。每一帧都和独立安装的 0.3.0 串行光栅器比较整幅 RGBA。表中是各版四轮 P50 的中位数，单位为毫秒。

| 源图 → 绘制目标 | A | B | 耗时下降 |
| --- | ---: | ---: | ---: |
| 512 × 512 → 1024 × 1024 | 3.197 | 2.967 | 7.2% |
| 1024 × 1024 → 541 × 541 | 0.988 | 0.933 | 5.5% |
| 640 × 360 透明 → 1280 × 720 | 3.070 | 2.569 | 16.3% |
| 1920 × 1080 → 1560 × 878 | 4.240 | 3.805 | 10.3% |
| 3840 × 2160 → 2064 × 1161 | 7.445 | 6.775 | 9.0% |
| 832 × 1216 透明 → 864 × 1263 | 3.684 | 3.033 | 17.7% |

这段计时覆盖清屏、纹理增量与光栅化，未包含 UI 构造、显存查询、窗口提交与模型推理。不同源图的绘制面积并不相同。3840 × 2160 是源纹理大小。单线程脚本以九行源图反复取样，主要衡量扫描线循环，无法直接换算整窗帧率。[逐轮数据和验证记录](image-batch-test.txt)

## 画面与进程显存

- **逐像素对照**。独立的单线程检查在 AVX2 和强制通用路径上各通过 78,208 组，包含宽度为零、单列源图、非整块宽度、反向 UV、原点特殊值和边界保护。另有 256 帧不同裁剪和步长、24 帧合成预览节点及 17 份本地工作流的 504 帧整幅画面与串行光栅器逐字节相同。工作流只读，未提交模型任务，文件摘要未变。
- **预览节点**。在 2160 × 1350 隐藏窗口平移缩放一张 1024 × 576 的合成预览。左半不透明，右半有透明度渐变。1,467 帧均检测到可见预览网格。P95 帧间隔 12.14 ms，最长 17.06 ms，1 帧超过 16.67 ms。
- **SDXL**。隔离的 CUDA 后端使用内置双层子图，固定种子为 12345。Rust 窗口显示全部 8 张实时预览。共检查 3,368,715 个实时预览像素和 305,488 个成图缩略图像素，与独立串行绘制的 RGB 一致，扣除来源标签遮挡的 740 个像素。原图 1:1 显示、上传后重新加载、原版前端独立生成分别对照 1,048,576 个 RGB 像素，均无差异。9,419 帧中 P95 间隔 5.42 ms，最长 26.80 ms，8 帧超过 16.67 ms。测量包含额外的逐帧对照开销。
- **显存范围**。两个隐藏窗口合计 10,886 次前端进程 DXGI 采样，本地和非本地显存峰值均为 0 B。模型采样和解码运行在独立的 CUDA 进程。采样不包含桌面合成器、两次读数之间的瞬态分配或原版浏览器进程。隐藏窗口的提交时间也无法反映实体显示器的刷新延迟。

## 复测

在项目根目录用 PowerShell 执行。窗口回放只加载内置预览节点。它会检查该节点的预览纹理确实出现在可见网格中，隐藏窗口不抢占鼠标与键盘。要检查本地画布，可额外设置变量 `BETTER_CUI_WORKFLOW_TRACE` 指向工作流目录，并运行 `fixed_raster_trace`。真实 SDXL 的复测方法见[隔离后端说明](sdxl-reuse.md#复测)。

```powershell
cargo test --release --locked --offline --features metrics texture_span -- --test-threads=1
cargo test --release --locked --offline --features metrics texture_span_trace -- --ignored --test-threads=1 --nocapture
cargo run --release --locked --offline --features metrics -- --preview-probe-hidden
cargo build --release --locked --offline
```

[单线程脚本](../scripts/check-image-row.rs)直接引用项目的扫描线和通用采样器。先按上方命令编译普通发行版，脚本的输出也放进本机项目的 Cargo 构建目录。省略 `--cfg 'feature="std"'` 可单独测试通用路径。

```powershell
$build = (cargo metadata --no-deps --format-version 1 --locked --offline | ConvertFrom-Json).build_directory
$deps = Join-Path $build 'release/deps'
$egui = Get-ChildItem -LiteralPath $deps -Filter 'libegui-*.rlib' | Sort-Object LastWriteTime -Descending | Select-Object -First 1
$exe = Join-Path $build 'check-image-row.exe'
rustc --edition 2024 -O --cfg 'feature="std"' --extern "egui=$($egui.FullName)" -L "dependency=$deps" scripts/check-image-row.rs -o $exe
& $exe
```

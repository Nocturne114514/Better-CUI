# 竖屏视频的 CPU 预览

![4K 竖屏方向测试图与逐帧播放控件](portrait.png)

## 使用方法

在「文件」中打开本地视频，或点输出节点上的缩略图进入查看器。手机拍摄的视频有时以横向像素保存，只用视频轨的矩阵指定播放方向。查看器顶部列出按方向换算后的分辨率。保存原文件会同时保留编码和矩阵，可直接交回原有流程。

- 支持进程内 H.264 解码器接受的 MP4、MOV 和 M4V，含直角旋转、水平或垂直镜像以及两者组合。轨道的平移量不影响单轨画面的包围盒。多视频轨、透视、错切、非单位比例或任意角度旋转仍需兼容解码器。
- 画布封面、悬停预览、播放、跳转和本地分镜扫描使用同一显示方向。源帧尺寸仍按编码轨检查。颜色转换和缩小先完成，随后在解码线程中重排像素。镜像或 180° 在当前缓冲区处理，交换长宽时暂用一张预览尺寸的缓冲区。
- 测试素材为合成图形，影片本身不含音乐。旋转矩阵的数学测试包含八种方向和无效矩阵。变帧率样例只修改内存中的矩阵，核对全部 21 帧、原始时间表、7 个跳转位置和原文件导出字节。另用 FFmpeg 重新封装的样片做窗口测试。FFprobe 报告重封装后视频轨由 2.49 秒变为 2.51 秒，音轨仍为 2.50 秒。两项测试各自以实际轨道为准。

## 本机结果

在 2160×1350 隐藏窗口持续平移缩放，30 秒测试片从头播放到结束。片源每秒 30 帧，3840×2160 的编码画面按竖屏矩阵显示为 2160×3840，提交给查看器的预览为 1080×1920。播放器交付了全部 900 帧，末帧与独立定位结果相同。首帧等待 102.9 毫秒，最大连续交付间隔 42.4 毫秒，累计等待解码器 14.0 毫秒。前端进程 30,260 次 DXGI 采样的本地及非本地显存峰值均为 0 B。

横屏对照也完整交付 900 帧，首轮有 8 次交付间隔超过 50 毫秒，最长 152.3 毫秒，累计缓冲 371.6 毫秒。重新运行同一程序和文件，最长间隔降到 41.4 毫秒，累计缓冲 23.0 毫秒。保留两轮数据，尚不能确定首轮波动原因。

另在不受播放时钟影响的逐帧测试中，把横屏顺序解码与竖屏分段解码的 900 张预览逐个像素比较。1,866,240,000 个像素和全部时间戳一致。以上均使用同一段合成视频，不涵盖所有手机编码参数。

## 暂停时的缓存与播放间隔

暂停或拖动进度条时，播放器断开解码队列，保留当前画面和原文件。暂停状态下单步或定位只请求一帧。进程内 H.264 和动图解码器发出目标图后退出，兼容路径限制 FFmpeg 输出一帧。恢复播放时重建连续流，等对应的图像到达再启动计时和声音。长关键帧间隔、长动图或外部进程启动可能使恢复稍有延迟。

同一段 30 秒横屏测试片在本次改动前后各复测两轮。四轮均交付 900 帧且末帧一致，未重现此前 152.3 毫秒的停顿。两次新版测量共 55,074 次前端显存采样，本地与非本地峰值均为 0 B。[分段计时与回归记录](playback-timing-test.txt)包含每轮记录和变帧率对照。

| 运行 | 最长视频交付间隔 | 累计缓冲 | 最长窗口提交间隔 | 窗口间隔 P95 |
| --- | ---: | ---: | ---: | ---: |
| 修改前第一轮 | 37.1 ms | 0.0 ms | 未采集 | 2.24 ms |
| 修改前第二轮 | 36.8 ms | 2.3 ms | 未采集 | 2.00 ms |
| 修改后第一轮 | 36.2 ms | 1.6 ms | 7.15 ms | 1.78 ms |
| 修改后第二轮 | 37.3 ms | 0.0 ms | 11.38 ms | 1.89 ms |

这些测量无法证明旧的停顿已消失。第二轮分段解码单帧最长耗时 64.19 毫秒，预读队列吸收了部分耗时。各阶段峰值可能发生在不同帧上。

另将 H.264 和 VP9 测试片交给 FFmpeg 软件解码。两次暂停定位都只输出 1 帧，连续读取分别得到 21 帧和 63 帧。4 个子进程合计取得 122 次完整的显存采样，两个内存组的峰值均为 0 B。启动期 22 次和退出期 10 次无读数，均未当作零值。此项单独测试解码管道，未测探测、封面、音频进程或两次采样之间的瞬时分配。

## 复测

下面的命令在项目根目录运行。FFmpeg 只用于制作测试片，播放和分镜扫描在 Rust 进程中完成。已有同名片源时 FFmpeg 会拒绝覆盖。Windows x64 上构建带计量的程序，已安装 NASM 时可省略 `-FetchNasm`。

```powershell
.\scripts\build-video.ps1 -FetchNasm -Metrics
ffmpeg -hide_banner -loglevel error -n -f lavfi -i "testsrc2=size=3840x2160:rate=30:duration=30" -an -c:v libx264 -preset veryfast -crf 22 -threads 3 -pix_fmt yuv420p -bf 2 -g 30 -movflags +faststart target/rotatevid-landscape.mp4
ffmpeg -hide_banner -loglevel error -n -display_rotation 90 -i target/rotatevid-landscape.mp4 -c copy -movflags +faststart target/rotatevid-portrait.mp4
ffmpeg -hide_banner -loglevel error -n -display_rotation 90 -i examples/timing.mp4 -c copy target/rotatevid-timing.mp4
$env:BETTER_CUI_INTERNAL_ONLY = '1'
$env:BETTER_CUI_VIDEO_TRACE = '1'
$env:BETTER_CUI_PORTRAIT_TEST = '1'
cargo test --release --locked --features metrics media::avc::orientation_tests -- --test-threads=1 --nocapture
.\target\release\Better-CUI.exe --video-probe-hidden target/rotatevid-timing.mp4 --full
.\target\release\Better-CUI.exe --video-probe-hidden target/rotatevid-portrait.mp4 --full
.\target\release\Better-CUI.exe --video-probe-hidden target/rotatevid-landscape.mp4 --full
.\target\release\Better-CUI.exe --video-probe-hidden examples/timing.mp4 --full
cargo build --release --locked
```

`--full` 在测量前从独立的文件句柄解码一张末帧作为参考。窗口禁用循环，按正常的时间轴从头播到片尾，停止后核对画面和播放位置。固定 12 秒循环测量仍是默认方式。`media_frames` 是一共交给界面的新画面数，`skipped` 是帧表总数减去交付数，窗口重绘可能多次显示同一张视频画面。

计量版的 `gaps_over_1_5_frames` 按上一帧应显示时长的 1.5 倍判定。曾经使用全片平均值，导致 `examples/timing.mp4` 的正常长帧出现 5 次误报。现在 21 帧完整交付，误报为零。`max_hold_overrun_ms` 是实际交付间隔超出计划时长的最大值，`max_buffering_per_gap_ms` 是两次交付之间累计的最大缓冲等待。循环交界另外计时。

开启 `BETTER_CUI_VIDEO_TRACE` 后，计量版在分段播放时分别输出每路的同步段首帧、后续帧解码和颜色转换峰值。解码时间含读取和调度，不含向已满通道发送时的阻塞。`lane_wait_next_max_ms` 记录第一帧之后合并两路视频时等待数据的最长时间。`window_max_ms` 按相邻窗口提交计时，包括事件等待。普通发行版不启用分段计时。

[本机测试记录](portrait-test.txt)同时保留逐帧正确性和实时播放两种结果。

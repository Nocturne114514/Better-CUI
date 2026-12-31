//! 高分辨率视频可从独立同步点并行读取。只预读有限数量的帧，绝不缓存整段视频。
//! 两个读取器分别持有独立文件位置，解码器的参考像素和重排队列也互不共享。
use super::*;
use std::sync::mpsc::sync_channel;

#[derive(Clone, Copy)]
struct Part {
    start: f64,
    // 原始包号从 1 开始，显示序号从 0 开始。下一起点的零基序号
    // 恰好是本段最后一个包的一基序号。
    last: u32,
    frames: usize,
}

fn parts(movie: &Movie, start: f64) -> Vec<Part> {
    let timeline = &movie.times;
    let (mut first, _) = timeline.seek(start);
    let mut at = start;
    let mut out = vec![];
    let end = timeline.preroll + timeline.starts.len();
    for rank in timeline.sync_points().iter().copied() {
        // 极短片段没有收益，合并至相邻片段，避免逐帧新建解码器。
        if rank < first + 6 || rank + 6 > end {
            continue;
        }
        out.push(Part {
            start: at,
            last: rank as u32,
            frames: rank - first,
        });
        at = timeline.starts[rank - timeline.preroll];
        first = rank;
    }
    out.push(Part {
        start: at,
        last: movie.count,
        frames: end - first,
    });
    out
}

pub(super) fn stream(
    mut main: Movie,
    other: Option<File>,
    repeat: bool,
    start: f64,
    size: [usize; 2],
    cancel: &AtomicBool,
    mut emit: impl FnMut((f64, ColorImage)) -> bool,
) -> Result<()> {
    let orientation = main.orientation;
    let first_pass = other
        .as_ref()
        .map(|_| parts(&main, start))
        .unwrap_or_default();
    let Some(mut second) = other
        .filter(|_| repeat || first_pass.len() > 1)
        .and_then(|file| Movie::open(file).ok())
    else {
        // 第二个句柄不可用时也必须遵守已通知播放器的循环契约。
        let mut from = start;
        loop {
            let mut sent = false;
            let mut closed = false;
            main.run(from, cancel, |end, frame| {
                sent = true;
                closed = !emit((end, orientation.preview(frame, size)));
                !closed
            })?;
            if !repeat || closed || !sent || cancel.load(Ordering::Relaxed) {
                return Ok(());
            }
            from = 0.;
        }
    };
    ensure!(
        main.count == second.count
            && main.info.size == second.info.size
            && orientation == second.orientation
            && main.times.starts == second.times.starts,
        "预读视频索引发生变化"
    );
    // 从中间开始时只截短首轮。后一轮从 0 开始，解码器按完整的片段序列
    // 交替工作，不能每次循环都从第 0 路重排，否则奇数段素材会在回绕时卡住。
    // 两个生产线程和消费者使用同一份顺序，cycle 不复制任何视频帧。
    let restart = if repeat { parts(&main, 0.) } else { Vec::new() };
    let schedule = || first_pass.iter().chain(restart.iter().cycle());
    // 两路等待区合计不超过 128 MiB（不含解码器内部参考帧、当前帧和界面通道）。
    // 每个通道独立限流。若共用同一个队列，后一段可能先塞满并堵住当前段。
    let limit = ((64 << 20) / (size[0] * size[1] * 4)).clamp(1, 10);
    let (tx0, rx0) = sync_channel(limit);
    let (tx1, rx1) = sync_channel(limit);
    let consume = |movie: &mut Movie,
                   lane: usize,
                   tx: std::sync::mpsc::SyncSender<Result<(f64, ColorImage)>>| {
        // 仅在显式诊断时区分同步段首帧、连续解码和缩放。计时从上次
        // send 返回后开始，队列已满时生产者的主动等待不属于解码成本。
        #[cfg(feature = "metrics")]
        let mut trace = std::env::var_os("BETTER_CUI_VIDEO_TRACE").map(|_| [Duration::ZERO; 3]);
        for part in schedule().skip(lane).step_by(2) {
            if cancel.load(Ordering::Relaxed) {
                break;
            }
            let mut count = 0;
            let mut closed = false;
            #[cfg(feature = "metrics")]
            let mut start = Instant::now();
            let result = movie.run_until(part.start, part.last, cancel, |end, frame| {
                if count >= part.frames || cancel.load(Ordering::Relaxed) {
                    return false;
                }
                #[cfg(feature = "metrics")]
                let convert = Instant::now();
                let image = orientation.preview(frame, size);
                #[cfg(feature = "metrics")]
                if let Some(peaks) = &mut trace {
                    let bucket = usize::from(count > 0);
                    peaks[bucket] = peaks[bucket].max(convert - start);
                    peaks[2] = peaks[2].max(convert.elapsed());
                }
                count += 1;
                closed = tx.send(Ok((end, image))).is_err();
                #[cfg(feature = "metrics")]
                {
                    start = Instant::now();
                }
                !closed
            });
            if closed || cancel.load(Ordering::Relaxed) {
                break;
            }
            if let Err(e) = result.and_then(|_| {
                ensure!(count == part.frames, "分段视频未返回全部显示帧");
                Ok(())
            }) {
                let _ = tx.send(Err(e));
                break;
            }
        }
        #[cfg(feature = "metrics")]
        if let Some(peaks) = trace {
            let [first, next, convert] = peaks.map(|d| d.as_secs_f64() * 1000.);
            println!(
                "lane={lane} segment_first_max_ms={first:.2} decode_next_max_ms={next:.2} convert_max_ms={convert:.2}"
            );
        }
    };
    std::thread::scope(|s| {
        s.spawn(|| consume(&mut main, 0, tx0));
        s.spawn(|| consume(&mut second, 1, tx1));
        // 接收端必须在作用域等待前销毁。退出查看器或跳转会丢弃 UI 接收端，
        // 从而使本线程及两个阻塞在 send 的预读线程都能释放文件和帧缓存。
        let rx = [rx0, rx1];
        // 接收端确实需要等解码的时间。第一帧单独统计，后续等待可能
        // 被 UI 通道吸收，不能直接视为用户看到的卡顿。
        #[cfg(feature = "metrics")]
        let mut wait = std::env::var_os("BETTER_CUI_VIDEO_TRACE").map(|_| (None, Duration::ZERO));
        for (i, part) in schedule().enumerate() {
            for _ in 0..part.frames {
                if cancel.load(Ordering::Relaxed) {
                    return Ok(());
                }
                #[cfg(feature = "metrics")]
                let start = Instant::now();
                let frame = rx[i % 2].recv().context("视频预读线程已退出")??;
                #[cfg(feature = "metrics")]
                if let Some((first, peak)) = &mut wait {
                    if first.is_none() {
                        *first = Some(start.elapsed());
                    } else {
                        *peak = (*peak).max(start.elapsed());
                    }
                }
                if !emit(frame) {
                    return Ok(());
                }
            }
        }
        #[cfg(feature = "metrics")]
        if let Some((Some(first), peak)) = wait {
            println!(
                "lane_wait_first_ms={:.2} lane_wait_next_max_ms={:.2}",
                first.as_secs_f64() * 1000.,
                peak.as_secs_f64() * 1000.
            );
        }
        Ok(())
    })
}

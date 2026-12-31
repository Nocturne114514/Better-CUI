//! 将 FFprobe 提供的显示时间与软件解码器的 RGB 帧配对。只为完整、可校验的
//! WebM / MKV 视频轨建立表。其他情况沿用平均帧率兼容路径，绝不使用半张表。
use super::{Info, V};
use anyhow::{Context, Result};

/// 限制单次探测工作量，计入所有轨道。恰好到达上限也不能证明读到了片尾。
pub(super) const LIMIT: usize = 32_768;

fn seconds(v: &V) -> Option<f64> {
    v.as_str()?.parse::<f64>().ok().filter(|n| n.is_finite())
}

/// 视频包可以按解码顺序出现，例如 H.264 B 帧。先按 PTS 排序再配对，
/// 不累加 duration 字段，后者可能代表解码间隔而非画面停留时长。
pub(super) fn presentation(data: &V, video: &V, duration: f64) -> Option<Vec<f64>> {
    let packets = data["packets"].as_array()?;
    if packets.len() >= LIMIT
        || !matches!(
            video["codec_name"].as_str()?,
            "vp8" | "vp9" | "h264" | "hevc" | "av1"
        )
    {
        return None;
    }
    // -ss 相对于文件起点。音频预卷可能把容器起始时间移到零之前。
    let origin = seconds(&data["format"]["start_time"])?;
    let selected = video["index"].as_u64()?;
    let mut starts = vec![];
    for packet in packets {
        if packet["stream_index"].as_u64()? == selected {
            let at = seconds(&packet["pts_time"])? - origin;
            if !(0.0..duration).contains(&at) {
                return None;
            }
            starts.push(at);
        }
    }
    starts.sort_unstable_by(f64::total_cmp);
    // 两个包声明同一时间时，不能推断被合并或丢弃的画面。长音频前导
    // 也不能靠提前显示视频首帧消除。仅允许常见的短暂音频预卷。
    if *starts.first()? > 0.1 || starts.windows(2).any(|t| t[1] - t[0] < 0.0000005) {
        return None;
    }
    starts[0] = 0.;
    Some(starts)
}

/// Matroska 常用毫秒时间基，30 fps 可交替记录成 33 和 34 ms。
/// 界面标签容忍该取整误差，实际调度始终保留原始时间戳。
pub(super) fn variable(starts: &[f64], duration: f64) -> bool {
    let average = duration / starts.len() as f64;
    starts
        .windows(2)
        .any(|s| (s[1] - s[0] - average).abs() > 0.001001)
        || (duration - starts[starts.len() - 1] - average).abs() > 0.001001
}

pub(super) enum Schedule {
    Fixed(f64),
    Indexed(std::vec::IntoIter<f64>),
}

impl Schedule {
    /// 在保持区间中间恢复时，从当前画面的起点解码。播放器继续使用原来的
    /// 精确时间作为时钟起点，避免把已看过的部分再播放一次。暂停只复制一个截止时间。
    pub(super) fn new(starts: &[f64], info: Info, at: f64, playing: bool) -> (f64, Self) {
        if starts.is_empty() {
            return (at, Self::Fixed(1. / info.fps));
        }
        let index = starts
            .partition_point(|&s| s <= at + 1e-9)
            .saturating_sub(1);
        let ends: Vec<_> = starts[index + 1..]
            .iter()
            .copied()
            .chain([info.seconds])
            .take(if playing { starts.len() - index } else { 1 })
            .collect();
        (starts[index], Self::Indexed(ends.into_iter()))
    }

    pub(super) fn next_end(&mut self, previous: f64) -> Result<f64> {
        match self {
            Self::Fixed(step) => Ok(previous + *step),
            Self::Indexed(ends) => ends.next().context("视频帧数超过显示时间表"),
        }
    }

    pub(super) fn complete(&self) -> bool {
        matches!(self, Self::Fixed(_)) || matches!(self, Self::Indexed(ends) if ends.len() == 0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn reorder_selected_track_and_allow_audio_preroll() {
        let track = json!({"index":2,"codec_name":"h264"});
        let data = json!({"format":{"start_time":"-0.007"}, "packets":[
            {"stream_index":0}, {"stream_index":2,"pts_time":"0.000"},
            {"stream_index":2,"pts_time":"0.293"}, {"stream_index":1,"pts_time":"0.070"},
            {"stream_index":2,"pts_time":"0.063"}
        ]});
        let times = presentation(&data, &track, 0.5).unwrap();
        assert_eq!(times.len(), 3);
        assert_eq!(times[0], 0.);
        assert!((times[1] - 0.07).abs() < 1e-9 && (times[2] - 0.3).abs() < 1e-9);
        assert!(variable(&times, 0.5));
        assert!(!variable(&[0., 0.033, 0.067], 0.1));
    }

    #[test]
    fn partial_or_ambiguous_index_is_never_used() {
        let track = json!({"index":0,"codec_name":"vp9"});
        let mut data = json!({"format":{"start_time":"0"}, "packets":[
            {"stream_index":0,"pts_time":"0"}, {"stream_index":0,"pts_time":"1"}
        ]});
        for bad in ["N/A", "NaN", "-1", "0", "1", "2"] {
            data["packets"][1]["pts_time"] = json!(bad);
            assert!(presentation(&data, &track, 1.).is_none());
        }
        data["packets"] = V::Array(
            (0..LIMIT)
                .map(|n| json!({"stream_index":0,"pts_time":n.to_string()}))
                .collect(),
        );
        assert!(presentation(&data, &track, 40000.).is_none());
    }
}

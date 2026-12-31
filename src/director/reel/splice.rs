//! H3 映射按素材下标而非文件名定位。同一文件可以追加多次，裁掉整段
//! 也不能重排素材表，否则保留的帧和插件扩展字段将指向其他视频。
use super::*;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Frame {
    pub(super) clip: usize,
    pub(super) frame: usize,
}

pub(super) fn record(t: &V, index: usize) -> Result<&V> {
    let clips = list(&t["videoClips"]);
    if clips.is_empty() && index == 0 {
        return Ok(&t["video"]);
    }
    clips.get(index).context("帧映射引用的源视频不存在")
}

fn count(t: &V, index: usize) -> Result<usize> {
    let v = record(t, index)?;
    ensure!(
        !text(&v["videoFile"]).is_empty(),
        "素材 {} 缺少视频文件名",
        index + 1
    );
    v["sourceFrameCount"]
        .as_u64()
        .filter(|n| (1..=LIMIT as u64).contains(n))
        .map(|n| n as usize)
        .context("源帧数无效")
}

/// 校验显式映射和旧版稀疏区间。没有独立素材表的单源时间线使用主视频。
pub(super) fn mapping(root: &V, total: usize) -> Result<Vec<Frame>> {
    let video = &root["video"];
    let data = &video["frameMap"];
    ensure!(data.is_null() || data.is_array(), "无效帧映射");
    let map = list(data);
    if !map.is_empty() {
        ensure!(map.len() == total, "帧映射长度错误");
        return map
            .iter()
            .map(|entry| {
                let clip = match entry.get("clip").or_else(|| entry.get("videoClip")) {
                    None => 0,
                    Some(n) => n.as_u64().context("素材编号无效")? as usize,
                };
                let frame = entry
                    .as_u64()
                    .or_else(|| entry["frame"].as_u64())
                    .context("源帧无效")? as usize;
                ensure!(frame < count(root, clip)?, "素材 {} 源帧越界", clip + 1);
                Ok(Frame { clip, frame })
            })
            .collect();
    }
    ensure!(
        list(&root["videoClips"]).len() <= 1,
        "多源时间线缺少明确帧映射"
    );
    let count = count(root, 0)?;
    let ranges = video
        .get("deletedSourceRanges")
        .unwrap_or(&video["deleted_source_ranges"]);
    ensure!(ranges.is_null() || ranges.is_array(), "删除区间无效");
    let mut deleted = vec![false; count];
    let mut remaining = count;
    for pair in list(ranges) {
        let a = pair[0].as_u64().context("缺少区间起点")? as usize;
        let b = pair[1].as_u64().context("缺少区间终点")? as usize;
        ensure!(
            a < b && b <= count && b - a <= remaining && !deleted[a..b].contains(&true),
            "删除区间越界或重叠"
        );
        deleted[a..b].fill(true);
        remaining -= b - a;
    }
    ensure!(remaining == total, "删除区间与时间线长度不符");
    Ok((0..count)
        .filter(|i| !deleted[*i])
        .map(|frame| Frame { clip: 0, frame })
        .collect())
}

/// 所有可能失败的改写先在根对象副本内完成。更新两个副本时分别保留未知字段。
pub(super) fn write_map(root: &mut V, task: &str, map: &[Frame], cursor: usize) -> Result<()> {
    ensure!(
        (4..=LIMIT).contains(&map.len()) && cursor < map.len(),
        "时间线长度或播放位置无效"
    );
    let entries = V::Array(
        map.iter()
            .map(|f| json!({"clip":f.clip,"frame":f.frame}))
            .collect(),
    );
    for workspace in [false, true] {
        let target = if workspace {
            &mut root["videoWorkspaces"][task]
        } else {
            &mut *root
        };
        let video = &mut target["video"];
        video["frameMap"] = entries.clone();
        video["deletedSourceRanges"] = json!([]);
        video
            .as_object_mut()
            .context("视频描述无效")?
            .remove("deleted_source_ranges");
        target["totalFrames"] = json!(map.len());
        if workspace {
            target["currentFrame"] = json!(cursor);
        }
    }
    ensure!(
        root.to_string().len() <= 8 * 1024 * 1024,
        "编辑后时间线超过 8 MiB"
    );
    Ok(())
}

impl Editor {
    /// 追加时新素材的原生帧率只作元数据，逻辑帧数按既有项目帧率换算。
    /// 主视频 sourceFrameCount 属于第一份源素材，不能替换成拼接后的总长度。
    pub(super) fn append_source(&mut self, source: Original, name: &str) -> Result<()> {
        let prev = self.total();
        ensure!(self.clips.len() < 4096, "分段已达 4096");
        let mut map = mapping(&self.root, prev)?;
        let (info, _, _) = metadata(&source)?;
        let n = (info.seconds * self.fps).round() as usize;
        ensure!(
            n >= 4 && prev + n <= LIMIT,
            "追加后须在 100000 帧内，新片段至少 4 帧"
        );
        let mut root = self.root.clone();
        let index = list(&root["videoClips"]).len().max(1);
        let mut added = make_record(&source, name, info, n)?;
        // 原版统一按主视频画幅存储，不能用新片分辨率覆盖其他素材。
        added["storageWidth"] = root["width"].clone();
        added["storageHeight"] = root["height"].clone();
        let mut item = video::blank_segment(n);
        item["videoClipId"] = added["id"].clone();
        item["start"] = json!(prev);
        // 执行区和工作区可能各有额外字段，追加不能用其中一份覆盖另一份。
        let primary_id = root["video"]["id"]
            .as_str()
            .map_or_else(fresh_id, |id| json!(id));
        for workspace in [false, true] {
            let target = if workspace {
                &mut root["videoWorkspaces"][&self.task]
            } else {
                &mut root
            };
            if list(&target["videoClips"]).is_empty() {
                let mut primary = target["video"].clone();
                let fields = primary.as_object_mut().context("无主素材")?;
                for k in [
                    "frames",
                    "frameMap",
                    "deletedSourceRanges",
                    "deleted_source_ranges",
                ] {
                    fields.remove(k);
                }
                primary["id"] = primary_id.clone();
                target["video"]["id"] = primary_id.clone();
                target["videoClips"] = json!([primary]);
            }
            let clips = target["videoClips"]
                .as_array_mut()
                .context("工作区视频列表无效")?;
            ensure!(clips.len() == index, "执行区与保存区的素材数不匹配");
            clips.push(added.clone());
        }
        map.extend((0..n).map(|frame| Frame { clip: index, frame }));
        write_map(&mut root, &self.task, &map, prev)?;
        self.root = root;
        self.selected = self.clips.len();
        self.clips.push(Clip {
            workspace: item.clone(),
            item,
            frames: n,
            seconds: n as f64 / self.fps,
            enabled: true,
        });
        self.reel.bind(index, source, map, self.fps, prev, false);
        self.reel.range = None;
        self.cut_frame = None;
        self.dirty = true;
        Ok(())
    }

    /// 移动整个逻辑帧切片，不能只换片段的提示词。下标按移走后的序列解释。
    pub(in crate::director) fn move_video(&mut self, to: usize) -> Result<()> {
        ensure!(to < self.clips.len(), "目标片段不存在");
        if to == self.selected {
            return Ok(());
        }
        let mut map = mapping(&self.root, self.total())?;
        let start: usize = self.clips[..self.selected].iter().map(|c| c.frames).sum();
        let end = start + self.clips[self.selected].frames;
        let mut order = self.clips.clone();
        let clip = order.remove(self.selected);
        let at: usize = order[..to].iter().map(|c| c.frames).sum();
        order.insert(to, clip);
        let slice: Vec<_> = map.drain(start..end).collect();
        map.splice(at..at, slice);
        let mut root = self.root.clone();
        write_map(&mut root, &self.task, &map, at)?;
        self.root = root;
        self.clips = order;
        self.selected = to;
        self.cut_frame = None;
        self.reel.range = None;
        if let Some(view) = &mut self.reel.view {
            view.remap(map, at, self.fps);
        }
        self.dirty = true;
        Ok(())
    }
}

//! H3 v4 源视频使用绝对帧区间，不能按 v5 生成时长取整。当前任务的执行数据
//! 和 videoWorkspaces 各有一份。切换时保留各自的解码映射、播放位置和未识别字段。
use super::*;

const BATCH_VIEW: &str = "better_cui_h3_batch_view";
const COMMON: [&str; 6] = [
    "commonEnabled",
    "commonCollapsed",
    "prompt",
    "refs",
    "refAudios",
    "refVideos",
];

pub(super) fn task(key: &str) -> bool {
    matches!(key, "v2v" | "rv2v")
}

fn blank_media() -> V {
    json!({"fileName":"","videoFile":"","subfolder":"","type":"input","frames":[],"frameMap":[],
        "deletedSourceRanges":[],"sourceFrameCount":0,"width":0,"height":0})
}

/// 原版把空对象在首次挂载时扩展为标准引用。只补空对象，保留已存在的素材。
pub(super) fn normalize_reference(t: &mut V) {
    if t["global"]["referenceVideo"]
        .as_object()
        .is_some_and(|v| v.is_empty())
    {
        t["global"]["referenceVideo"] =
            json!({"videoFile":"","fileName":"","type":"input","subfolder":""});
    }
}

pub(super) fn blank_segment(total: usize) -> V {
    json!({"id":fresh_id(),"start":0,"length":total,"prompt":"","taskType":"","refs":[],
        "referenceVideo":{"videoFile":"","fileName":"","type":"input","subfolder":""},
        "refAudios":[],"refVideos":[]})
}

/// 空工作区只有在首次分段编辑或重新激活时才建立全长片段。浏览、取消和
/// 修改全局提示词都不会生成片段。分叉的执行区和保存区不能互相覆盖。
pub(super) fn read(idx: usize, v: &V, root: V, key: &str, fps: f64) -> Result<Editor> {
    ensure!(
        root["version"] == 4 && root["timelineMode"] == "video",
        "需要 v4 源视频时间线"
    );
    let ws = &root["videoWorkspaces"][key];
    let total = root["totalFrames"]
        .as_u64()
        .filter(|x| (4..=LIMIT as u64).contains(x))
        .context("源视频总帧数无效")? as usize;
    ensure!(
        ws.is_object()
            && root["video"].is_object()
            && ws["video"].is_object()
            && root["segments"].is_array()
            && ws["segments"].is_array()
            && ws["totalFrames"] == root["totalFrames"]
            && ws["frameRate"].as_f64() == Some(fps)
            && ws["globalCommon"].is_object()
            && root["output"].is_object()
            && root["global"]["prompt"].is_string()
            && COMMON
                .iter()
                .all(|k| root["global"][*k] == ws["globalCommon"][*k])
            && root["videoClips"].is_array()
            && ws["videoClips"].is_array()
            && list(&root["videoClips"]).len() == list(&ws["videoClips"]).len()
            && list(&root["videoClips"])
                .iter()
                .zip(list(&ws["videoClips"]))
                .all(|(a, b)| {
                    [
                        "fileName",
                        "videoFile",
                        "subfolder",
                        "frameMap",
                        "sourceFrameCount",
                    ]
                    .iter()
                    .all(|k| a[*k] == b[*k])
                })
            && [
                "fileName",
                "videoFile",
                "subfolder",
                "frameMap",
                "deletedSourceRanges",
                "deleted_source_ranges"
            ]
            .iter()
            .all(|k| root["video"][*k] == ws["video"][*k])
            && ["runSelection", "runSelectEnabled"]
                .iter()
                .all(|k| root[*k] == ws[*k]),
        "源视频与已保存工作区不匹配"
    );
    let raw = list(&root["segments"]);
    let saved = list(&ws["segments"]);
    ensure!(
        raw.len() == saved.len() && raw.len() <= 4096,
        "源视频分段数量不匹配"
    );
    let selective = root["runSelectEnabled"] == true && raw.len() > 1;
    let mut clips = Vec::new();
    let mut start = 0;
    let mut ids = std::collections::HashSet::new();
    for (i, (item, workspace)) in raw.iter().zip(saved).enumerate() {
        let frames = item["length"]
            .as_u64()
            .filter(|x| (4..=total as u64).contains(x))
            .context("源视频片段长度无效")? as usize;
        ensure!(
            item["id"].is_string()
                && ids.insert(&item["id"])
                && item["prompt"].is_string()
                && item["start"] == start
                && ["id", "prompt", "start", "length"]
                    .iter()
                    .all(|k| item[*k] == workspace[*k]),
            "第 {} 段的帧区间或工作区不一致",
            i + 1
        );
        clips.push(Clip {
            item: item.clone(),
            workspace: workspace.clone(),
            frames,
            seconds: frames as f64 / fps,
            enabled: !selective || list(&root["runSelection"]).contains(&json!(i)),
        });
        start += frames;
    }
    if clips.is_empty() {
        let item = blank_segment(total);
        clips.push(Clip {
            workspace: item.clone(),
            item,
            frames: total,
            seconds: total as f64 / fps,
            enabled: true,
        });
    } else {
        ensure!(start == total, "源视频片段未覆盖完整时间线");
    }
    let selected = (ws["selectedIndex"].as_u64().unwrap_or(0) as usize).min(clips.len() - 1);
    Ok(Editor {
        idx,
        original: v[TRACK].clone(),
        root,
        task: key.into(),
        fps,
        clips,
        selected,
        selective,
        drag: None,
        pictures: Default::default(),
        reel: Default::default(),
        cut_frame: None,
        duration_draft: None,
        dirty: false,
        error: String::new(),
    })
}

/// 使用原始素材宽高按长边缩放到 32 像素网格。无源时原版保留长边预算和
/// 一行网格，不能将上一个生成画幅当成真实的视频尺寸。
fn dimensions(root: &V, edge: u64) -> [u64; 2] {
    let clips = list(&root["videoClips"]);
    let mut sources = clips
        .iter()
        .chain(clips.is_empty().then_some(&root["video"]));
    let Some((w, h)) = sources.find_map(|v| {
        let w = v["width"].as_f64()?;
        let h = v["height"].as_f64()?;
        (w > 0. && h > 0.).then_some((w, h))
    }) else {
        return [edge, 32];
    };
    let scale = (edge as f64 / w.max(h)).min(1.);
    [w, h].map(|x| ((x * scale / 32.).round().max(1.) as u64) * 32)
}

pub(super) fn write(node: &mut V, t: V) -> Result<()> {
    let body = t.to_string();
    ensure!(body.len() <= 8 * 1024 * 1024, "时间线超过 8 MiB");
    let v = &mut node["widgets_values"];
    v[TRACK] = V::String(body);
    for (i, k) in [
        (6, "frameRate"),
        (7, "width"),
        (8, "height"),
        (9, "refMaxSize"),
        (TOTAL, "totalFrames"),
    ] {
        v[i] = t[k].clone();
    }
    v[1] = t["global"]["prompt"].clone();
    ensure!(known(node), "源视频工作区参数缺失");
    Editor::read(0, node)?;
    crate::prompt::sync_named(node, &META);
    Ok(())
}

/// videoWorkspaces 内 sourceFrameCount 为 0 时，执行区会根据片段或总长补值。
/// 不将补值回灌到未加载素材的工作区，避免重开时误报已有源文件。
pub(super) fn output(t: &mut V, key: &str) -> Result<()> {
    let edge = t["output"]["longEdge"]
        .as_u64()
        .filter(|x| (32..=65536).contains(x))
        .context("源视频长边无效")?;
    // 切换当帧根节点仍可能是上一个任务的素材，按目标工作区计算。
    let [w, h] = dimensions(&t["videoWorkspaces"][key], edge);
    for (k, value) in [("width", w), ("height", h), ("refMaxSize", edge)] {
        t[k] = json!(value);
        if k != "refMaxSize" {
            t["output"][k] = json!(value);
        }
    }
    for k in ["video", "videoClips"] {
        let mut data = t["videoWorkspaces"][key][k].clone();
        let items = if k == "video" {
            std::slice::from_mut(&mut data)
        } else {
            data.as_array_mut().context("视频列表无效")?.as_mut_slice()
        };
        for item in items {
            ensure!(item.is_object(), "源视频描述无效");
            item["storageWidth"] = json!(w);
            item["storageHeight"] = json!(h);
        }
        t["videoWorkspaces"][key][k] = data.clone();
        t[k] = data;
    }
    let ws = &mut t["videoWorkspaces"][key];
    ws["storageWidth"] = json!(w);
    ws["storageHeight"] = json!(h);
    if t["video"]["sourceFrameCount"].as_u64().unwrap_or(0) == 0 {
        let n = list(&t["videoClips"])
            .iter()
            .try_fold(0u64, |s, c| {
                s.checked_add(c["sourceFrameCount"].as_u64().unwrap_or(0))
            })
            .context("视频长度溢出")?;
        if n > 0 {
            t["video"]["sourceFrameCount"] = json!(n);
        } else if list(&t["video"]["frameMap"]).is_empty() {
            t["video"]["sourceFrameCount"] = t["totalFrames"].clone();
        }
    }
    Ok(())
}

/// 切换到视频模式时临时记录生成画幅。它只随节点属性保存，避免源视频的
/// 长边换算覆盖自定义画幅，也不向后端 API 添加非标准参数。
pub(super) fn enter(node: &mut V, mut t: V, key: &str, from_batch: bool) -> Result<()> {
    ensure!(
        t["output"].is_object()
            && (t["videoWorkspaces"].is_null() || t["videoWorkspaces"].is_object()),
        "不支持此视频工作区格式"
    );
    if from_batch {
        ensure!(
            (node["properties"].is_null() || node["properties"].is_object())
                && node["properties"].get(BATCH_VIEW).is_none(),
            "生成画幅备份已存在"
        );
        ensure!(
            list(&t["videoClips"]).is_empty()
                && ["fileName", "videoFile"]
                    .iter()
                    .all(|k| text(&t["video"][*k]).is_empty())
                && list(&t["video"]["frames"]).is_empty(),
            "批量工作区带有未归档的视频素材"
        );
        node["properties"][BATCH_VIEW] = json!({"width":t["width"],"height":t["height"],"refMaxSize":t["refMaxSize"],"frameRate":t["frameRate"],
            "referenceVideo":t["global"]["referenceVideo"],"continuousReference":t["global"]["continuousReference"]});
    }
    let v = &node["widgets_values"];
    let mut ws = t["videoWorkspaces"][key].clone();
    if ws.is_null() {
        ws = json!({"selectedIndex":0,"currentFrame":0,"editMode":"global","runSelectEnabled":false,"runSelection":[],
          "totalFrames":v[TOTAL],"frameRate":v[6],"segments":[],"video":blank_media(),"videoClips":[],
          "globalCommon":{"commonEnabled":false,"commonCollapsed":false,"prompt":"","refs":[],"refAudios":[],"refVideos":[]}});
    } else if ws["segments"].is_array() && list(&ws["segments"]).is_empty() {
        let total = ws["totalFrames"].as_u64().context("视频工作区总帧数无效")?;
        ws["segments"] = json!([blank_segment(total as usize)]);
    }
    ensure!(
        ws.is_object() && ws["video"].is_object() && ws["globalCommon"].is_object(),
        "目标视频工作区不完整"
    );
    t["timelineMode"] = json!("video");
    t["version"] = json!(4);
    t["output"]["mode"] = json!("long_edge");
    t["global"]["taskType"] = v[0].clone();
    t["global"]["referenceVideo"] = json!({});
    t["global"]["continuousReference"] = json!(false);
    for k in COMMON {
        t["global"][k] = ws["globalCommon"][k].clone();
    }
    for k in [
        "segments",
        "totalFrames",
        "frameRate",
        "runSelection",
        "runSelectEnabled",
        "editMode",
        "videoClips",
    ] {
        t[k] = ws[k].clone();
    }
    if !list(&ws["segments"]).is_empty() {
        normalize_reference(&mut t);
    }
    t["videoWorkspaces"][key] = ws;
    output(&mut t, key)?;
    write(node, t)
}

/// 没有本程序的画幅记录时，从原版保存的宽高比与百万像素设置还原画幅。
/// 不将源视频长度套用到生成片段，后续由批量编辑器重算总帧数。
pub(super) fn leave(node: &mut V, t: &mut V) -> Result<()> {
    ensure!(
        t["output"].is_object()
            && (t["batchWorkspaces"].is_object() || t["batchWorkspaces"].is_null()),
        "批量工作区格式无效"
    );
    let saved = node["properties"]
        .as_object_mut()
        .and_then(|p| p.remove(BATCH_VIEW));
    if let Some(view) = saved {
        for k in ["width", "height", "refMaxSize", "frameRate"] {
            t[k] = view[k].clone();
        }
        // 原版重置空引用为 {}。有文件或扩展字段时完整恢复，不能用空对象覆盖素材。
        let blank = json!({"videoFile":"","fileName":"","type":"input","subfolder":""});
        if view["referenceVideo"] != blank {
            t["global"]["referenceVideo"] = view["referenceVideo"].clone();
        }
        t["global"]["continuousReference"] = view["continuousReference"].clone();
    } else {
        let out = &t["output"];
        let ratio = text(&out["aspectRatio"])
            .split_whitespace()
            .next()
            .unwrap_or("");
        if let Some((x, y)) = ratio.split_once(':')
            && let (Ok(x), Ok(y)) = (x.parse::<f64>(), y.parse::<f64>())
        {
            let mp = out["megapixels"].as_f64().context("缺少生成画幅像素值")?;
            let mult = out["multiple"].as_f64().unwrap_or(32.).max(8.);
            let scale = (mp * 1024. * 1024. / (x * y)).sqrt();
            let [w, h] = [x, y].map(|d| ((d * scale / mult).round() * mult) as u64);
            ensure!(
                (8..=65536).contains(&w) && (8..=65536).contains(&h),
                "生成画幅无效"
            );
            t["width"] = json!(w);
            t["height"] = json!(h);
            t["refMaxSize"] = json!(w.max(h));
        }
    }
    t["version"] = json!(5);
    t["timelineMode"] = json!("prompt_batch");
    t["output"]["mode"] = json!("fixed");
    for (i, k) in [
        (6, "frameRate"),
        (7, "width"),
        (8, "height"),
        (9, "refMaxSize"),
    ] {
        node["widgets_values"][i] = t[k].clone();
        if i != 6 {
            t["output"][if i == 9 { "longEdge" } else { k }] = t[k].clone();
        }
    }
    t["video"] = blank_media();
    t["videoClips"] = json!([]);
    Ok(())
}

/// 源视频的时间轴来自文件的帧区间。普通控件只能改公共提示词和长边。
pub(super) fn update(before: &V, node: &mut V, mut t: V, key: &str) -> Result<()> {
    let a = &before["widgets_values"];
    let v = &node["widgets_values"];
    ensure!(
        [6, 7, 8, TOTAL].iter().all(|i: &usize| v[*i] == a[*i]),
        "源视频尺寸、帧率和长度由素材决定，请调整长边或源文件"
    );
    if v[9] != a[9] {
        ensure!(
            t["output"]["mode"] == "long_edge",
            "固定画幅不能通过长边修改"
        );
        t["output"]["longEdge"] = v[9].clone();
        output(&mut t, key)?;
    }
    if v[1] != a[1] {
        t["global"]["prompt"] = v[1].clone();
        t["videoWorkspaces"][key]["globalCommon"]["prompt"] = v[1].clone();
    }
    write(node, t)
}

impl Editor {
    /// 每段至少 4 帧。左右片段继承同一提示词和引用，独立 ID 防止
    /// 原版重开后将两段编辑状态合并。所有片段帧数之和保持不变。
    pub(super) fn split_video(&mut self, left: usize) {
        let c = &self.clips[self.selected];
        if self.clips.len() >= 4096 || left < 4 || left > c.frames.saturating_sub(4) {
            return;
        }
        let mut right = c.clone();
        right.frames -= left;
        right.seconds = right.frames as f64 / self.fps;
        let id = fresh_id();
        right.item["id"] = id.clone();
        right.workspace["id"] = id;
        self.clips[self.selected].frames = left;
        self.clips[self.selected].seconds = left as f64 / self.fps;
        self.selected += 1;
        self.clips.insert(self.selected, right);
        self.cut_frame = None;
        self.dirty = true;
    }

    /// 素材接缝不是普通提示词分隔线，原版不允许删除该切点。
    fn mergeable(&self) -> bool {
        if self.selected + 1 >= self.clips.len() {
            return false;
        }
        let map = list(&self.root["video"]["frameMap"]);
        if map.is_empty() {
            return true;
        }
        let at: usize = self.clips[..=self.selected].iter().map(|c| c.frames).sum();
        let slot = |p: &V| {
            p.get("clip")
                .or_else(|| p.get("videoClip"))
                .and_then(V::as_u64)
                .unwrap_or(0)
        };
        at < map.len() && slot(&map[at - 1]) == slot(&map[at])
    }
    fn merge_video(&mut self) {
        if !self.mergeable() {
            return;
        }
        let right = self.clips.remove(self.selected + 1);
        let c = &mut self.clips[self.selected];
        c.frames += right.frames;
        c.seconds = c.frames as f64 / self.fps;
        self.cut_frame = None;
        self.dirty = true;
    }

    pub(super) fn video_controls(&mut self, ui: &mut egui::Ui) {
        let n = self.clips[self.selected].frames;
        if n >= 8 {
            let mut cut = self
                .cut_frame
                .filter(|v| v.0 == self.selected)
                .map_or(n / 2, |v| v.1)
                .clamp(4, n - 4);
            ui.label("本段前");
            if ui
                .add(
                    egui::DragValue::new(&mut cut)
                        .range(4..=n - 4)
                        .suffix(" 帧"),
                )
                .changed()
            {
                self.cut_frame = Some((self.selected, cut));
            }
            if ui
                .add_enabled(self.clips.len() < 4096, egui::Button::new("切分"))
                .clicked()
            {
                self.split_video(cut);
            }
        }
        if ui
            .add_enabled(self.mergeable(), egui::Button::new("合并下一段"))
            .on_disabled_hover_text("末段或素材交界处不能合并")
            .on_hover_text("整个区间使用当前段的提示词和参考素材，下一段的参数将被移除")
            .clicked()
        {
            self.merge_video();
        }
        if !text(&self.root["video"]["videoFile"]).is_empty() {
            if ui
                .add_enabled(self.selected > 0, egui::Button::new("前移"))
                .clicked()
            {
                self.transfer(self.selected - 1);
            }
            if ui
                .add_enabled(
                    self.selected + 1 < self.clips.len(),
                    egui::Button::new("后移"),
                )
                .clicked()
            {
                self.transfer(self.selected + 1);
            }
            if ui
                .add_enabled(self.clips.len() > 1, egui::Button::new("删除本段"))
                .on_hover_text("移除本段画面与提示词，保留原文件")
                .clicked()
            {
                let start: usize = self.clips[..self.selected].iter().map(|c| c.frames).sum();
                self.error = self
                    .trim(start, start + self.clips[self.selected].frames, false)
                    .err()
                    .map_or(String::new(), |e| e.to_string());
                if self.error.is_empty() {
                    self.cue();
                }
            }
        }
        let source = &self.root["video"];
        if ["fileName", "videoFile"]
            .iter()
            .all(|k| text(&source[*k]).is_empty())
            && list(&self.root["videoClips"]).is_empty()
            && list(&source["frames"]).is_empty()
        {
            ui.colored_label(C::LIGHT_YELLOW, "尚无源视频，可连接后端上传");
        }
    }
}

// 只向对照程序输出内置示例。外部工作流始终在内存中验证。
#[cfg(test)]
mod tests {
    use super::*;
    fn switch(n: &V, mode: &str) -> Result<V> {
        let mut other = n.clone();
        other["widgets_values"][0] =
            crate::prompt::options(crate::prompt::spec(&META, "task_type"))
                .iter()
                .find(|v| text(v).split_whitespace().next() == Some(mode))
                .context("任务名缺失")?
                .clone();
        sync(n, &mut other)?;
        Ok(other)
    }
    #[test]
    fn director_video_workspace_roundtrip() -> Result<()> {
        let mut doc = crate::graph::parse(include_str!("../../examples/director.json"))?;
        let initial = doc["nodes"][0].clone();
        let v = switch(&initial, "v2v")?;
        let rv = switch(&v, "rv2v")?;
        let batch = switch(&rv, "t2v")?;
        let original = Editor::read(0, &initial)?;
        let restored = Editor::read(0, &batch)?;
        for k in [
            "segments",
            "output",
            "batchWorkspaces",
            "runSelection",
            "runSelectEnabled",
        ] {
            assert_eq!(original.root[k], restored.root[k], "{k}");
        }
        let mut e = Editor::read(0, &v)?;
        assert!(e.apply(&v)?.is_none());
        assert_eq!(e.total(), 389);
        e.split_video(123);
        e.split_video(122);
        e.clips[0].item["prompt"] = json!("晨雾中的灯塔");
        e.clips[1].item["prompt"] = json!("海鸟飞过");
        e.clips[2].item["prompt"] = json!("落日映在海面上");
        e.selective = true;
        e.clips[1].enabled = false;
        e.selected = 0;
        let edited = e.apply(&v)?.unwrap();
        let mut check = Editor::read(0, &edited)?;
        assert_eq!(check.root["runSelection"], json!([0, 2]));
        assert_eq!(check.root["segments"][2]["start"], 245);
        assert_eq!(check.root["segments"][2]["frameCount"], 144);
        assert!(check.root["segments"][2].get("durationSec").is_none());
        check.merge_video();
        let merged = check.apply(&edited)?.unwrap();
        assert_eq!(Editor::read(0, &merged)?.clips[0].frames, 245);
        let back = switch(&switch(&edited, "rv2v")?, "v2v")?;
        let again = Editor::read(0, &back)?;
        let expected = Editor::read(0, &edited)?;
        for k in ["segments", "output", "runSelection", "video", "videoClips"] {
            assert_eq!(again.root[k], expected.root[k]);
        }
        if let Some(dir) = std::env::var_os("BETTER_CUI_DIRECTOR_FIXTURE") {
            let mut cases = vec![];
            for n in [v, rv, batch, edited, back] {
                doc["nodes"][0] = n;
                cases.push(doc.clone());
            }
            crate::graph::write_new_json(
                &std::path::PathBuf::from(dir).join("video.json"),
                &V::Array(cases),
            )?;
        }
        Ok(())
    }

    #[test]
    fn director_video_frame_map_and_stale_data() -> Result<()> {
        let doc = crate::graph::parse(include_str!("../../examples/director.json"))?;
        let mut node = switch(&doc["nodes"][0], "v2v")?;
        let mut t = Editor::read(0, &node)?.root;
        let media = json!({"fileName":"local.mp4","videoFile":"local.mp4","width":1920,"height":1080,
            "sourceFrameCount":400,"frameMap":[0,1,2],"frames":[],"extra":{"kept":true}});
        t["videoWorkspaces"]["v2v"]["video"] = media;
        output(&mut t, "v2v")?;
        write(&mut node, t)?;
        assert_eq!(node["widgets_values"][8], 480);
        let mut e = Editor::read(0, &node)?;
        e.split_video(17);
        let out = e.apply(&node)?.unwrap();
        let after = switch(&switch(&out, "t2v")?, "v2v")?;
        let mut t = Editor::read(0, &after)?.root;
        assert_eq!(t["video"], e.root["video"]);
        t["segments"][0]["id"] = json!("stale");
        node["widgets_values"][TRACK] = json!(t.to_string());
        assert!(switch(&node, "r2v").is_err());
        Ok(())
    }
}

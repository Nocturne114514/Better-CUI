//! H3 多源视频。把时间线位置、源帧号和媒体显示时间分开。
//! 工作流里的路径仅作为后端输入引用，绝不能据此打开本机文件。
use super::*;
use crate::{
    gallery::Original,
    media::{self, Player},
};
use std::{
    path::Path,
    sync::{Arc, mpsc},
    time::{Duration, Instant},
};

mod shots;
mod splice;
use splice::{Frame, mapping, record, write_map};
fn descriptor(video: &V) -> Result<V> {
    ensure!(
        matches!(text(&video["type"]), "" | "input"),
        "只支持后端输入目录"
    );
    let file = text(&video["videoFile"]);
    let sub = text(&video["subfolder"]);
    let relative = if sub.is_empty() || file.starts_with(&format!("{sub}/")) {
        file.to_owned()
    } else {
        format!("{sub}/{file}")
    };
    let desc = crate::mask::descriptor(&relative)?;
    ensure!(
        desc["type"] == "input"
            && matches!(
                media::extension(text(&desc["filename"])),
                Some("mov" | "mp4" | "m4v")
            ),
        "请输入后端视频文件名"
    );
    Ok(desc)
}

fn fetch(base: &str, video: &V) -> Result<Original> {
    let desc = descriptor(video)?;
    let url = crate::backend::image_url(base, &desc)?;
    let mut response = crate::backend::http().get(url.as_str()).call()?;
    Ok(media::read_avc(
        text(&desc["filename"]),
        response
            .body_mut()
            .with_config()
            .limit((1 << 30) + 1)
            .reader(),
    )?
    .1)
}

fn local(path: &Path) -> Result<Original> {
    let name = path
        .file_name()
        .and_then(|x| x.to_str())
        .context("文件名无效")?;
    Ok(media::read_avc(name, std::fs::File::open(path)?)?.1)
}

fn metadata(source: &Original) -> Result<(media::Info, f64, usize)> {
    let info = source
        .media
        .filter(|i| i.video && i.codec == media::Codec::OpenH264)
        .context("请选择支持进程内 CPU 解码的 H.264 MP4 视频")?;
    let fps = (info.fps.clamp(1., 240.) * 100.).round() / 100.;
    let total = (info.seconds * fps).round() as usize;
    ensure!(
        (4..=LIMIT).contains(&total),
        "视频长度需在 4 至 100000 帧内"
    );
    Ok((info, fps, total))
}

/// 先探测再发送同一临时副本，防止文件替换，后端可为同名上传分配新名字。
fn upload(base: &str, path: &Path) -> Result<(Original, String)> {
    let name = path
        .file_name()
        .and_then(|x| x.to_str())
        .context("文件名无效")?;
    let source = local(path)?;
    metadata(&source)?;
    let actual = crate::upload::post(
        base,
        name,
        "application/octet-stream",
        std::fs::File::open(&source.path)?,
    )?;
    Ok((source, actual))
}

type Sources = std::collections::BTreeMap<usize, Arc<Original>>;
struct Playback {
    // 仅缓存用户主动关联的临时文件。一次最多打开一个播放器与解码管道。
    sources: Sources,
    player: Option<Player>,
    map: Vec<Frame>,
    cursor: usize,
    last: Option<Arc<egui::ColorImage>>,
    texture: Option<egui::TextureHandle>,
    frames: usize,
    loops: usize,
    jumps: usize,
    switches: usize,
    segment: bool,
    span: std::ops::Range<usize>,
}
impl Playback {
    fn new(sources: Sources, map: Vec<Frame>, fps: f64, cursor: usize, playing: bool) -> Self {
        let mut this = Self {
            sources,
            player: None,
            span: 0..map.len(),
            segment: false,
            map,
            cursor,
            last: None,
            texture: None,
            frames: 0,
            loops: 0,
            jumps: 0,
            switches: 0,
        };
        this.seek(cursor, fps, playing);
        this
    }
    fn remap(&mut self, map: Vec<Frame>, at: usize, fps: f64) {
        // 彻底裁去某份素材后，提前释放其本地临时文件。素材表下标保持原样。
        let used: std::collections::HashSet<_> = map.iter().map(|p| p.clip).collect();
        self.sources.retain(|k, _| used.contains(k));
        self.map = map;
        self.segment = false;
        self.span = 0..self.map.len();
        self.seek(at, fps, false);
        self.last = None;
        self.texture = None;
    }
    fn playing(&self) -> bool {
        self.player.as_ref().is_some_and(|p| p.playing)
    }
    fn error(&self) -> &str {
        self.player.as_ref().map_or(
            "当前素材未关联，请选择对应文件或从后端读取",
            |p| p.error.as_str(),
        )
    }
    fn seek(&mut self, at: usize, fps: f64, playing: bool) {
        self.cursor = at;
        let point = self.map[at];
        let Some(src) = self.sources.get(&point.clip) else {
            self.player = None;
            self.last = None;
            self.texture = None;
            return;
        };
        if !self.player.as_ref().is_some_and(|p| p.matches(src)) {
            self.switches += usize::from(self.player.is_some());
            self.player = Some(Player::timeline(src.clone()));
            self.last = None;
            self.texture = None;
        }
        let p = self.player.as_mut().unwrap();
        p.playing = playing;
        p.frame = None;
        p.seek(point.frame as f64 / fps);
    }
    /// 连续区间复用解码器。先拦截已裁掉的帧，再提交画面。相邻素材恰好
    /// 使用相邻源帧号也必须切换解码器，不能只检查数值是否连续。
    fn update(&mut self, ctx: &egui::Context, fps: f64) {
        let Some(player) = &mut self.player else {
            return;
        };
        let running = player.playing;
        player.update(ctx);
        if !player.error.is_empty() {
            return;
        }
        if running {
            let now = (player.position() * fps + 1e-8).floor() as usize;
            while now > self.map[self.cursor].frame || !player.playing {
                let next = self.cursor + 1;
                if next == self.span.end {
                    self.loops += 1;
                    self.seek(self.span.start, fps, true);
                    ctx.request_repaint();
                    return;
                }
                let a = self.map[self.cursor];
                let b = self.map[next];
                if a.clip != b.clip || a.frame + 1 != b.frame {
                    self.jumps += 1;
                    self.seek(next, fps, true);
                    ctx.request_repaint();
                    return;
                }
                self.cursor = next;
            }
        }
        if let Some(img) = &player.frame
            && self
                .last
                .as_ref()
                .is_none_or(|last| !Arc::ptr_eq(last, img))
        {
            self.frames += 1;
            self.last = Some(img.clone());
            // 本项目的 egui 纹理由 CPU 光栅器管理，只保留当前显示帧。
            let pixels = img.as_ref().clone();
            if let Some(t) = &mut self.texture {
                t.set(pixels, egui::TextureOptions::LINEAR);
            } else {
                self.texture =
                    Some(ctx.load_texture("director-video", pixels, egui::TextureOptions::LINEAR));
            }
        }
    }
}

enum Loaded {
    Replace(Original, String),
    Append(Original, String),
    Preview(usize, Original),
    Cuts(Vec<usize>),
}
/// 与 JSON.stringify 一致，整秒和整数帧率不附加 .0，避免时间线字符串重存变化。
fn media_number(n: f64) -> V {
    if n.fract() == 0. {
        json!(n as u64)
    } else {
        json!(n)
    }
}
fn make_record(source: &Original, name: &str, info: media::Info, total: usize) -> Result<V> {
    let desc = descriptor(&json!({"videoFile":name}))?;
    let [w, h] = info.size;
    Ok(
        json!({"id":fresh_id(),"fileName":desc["filename"],"videoFile":name,
        "subfolder":desc["subfolder"],"type":"input","width":w,"height":h,"duration":media_number(info.seconds),
        "nativeFps":media_number(info.fps),"nativeFrameCount":source.frame_starts.len(),"sourceFrameCount":total}),
    )
}
/// 文件关联按用户指定的素材编号进行，绝不访问工作流里留下的本地路径。
fn validate_source(source: &Original, v: &V, map: &[Frame], index: usize, fps: f64) -> Result<()> {
    let (info, _, _) = metadata(source)?;
    ensure!(
        info.size[0] == v["width"]
            && info.size[1] == v["height"]
            && v["duration"]
                .as_f64()
                .is_none_or(|d| (d - info.seconds).abs() <= 1. / fps)
            && map
                .iter()
                .filter(|p| p.clip == index)
                .all(|p| (p.frame as f64) < info.seconds * fps),
        "素材 {} 尺寸、时长或帧映射不匹配",
        index + 1
    );
    Ok(())
}
#[derive(Default)]
pub(super) struct Reel {
    base: Option<String>,
    pending: Option<mpsc::Receiver<Result<Loaded>>>,
    view: Option<Playback>,
    range: Option<[usize; 2]>,
    slot: usize,
    shots: shots::Shots,
    probe: bool,
}
impl Reel {
    fn bind(
        &mut self,
        index: usize,
        source: Original,
        map: Vec<Frame>,
        fps: f64,
        at: usize,
        probe: bool,
    ) {
        let mut sources = self.view.take().map_or_else(Sources::new, |v| v.sources);
        sources.insert(index, Arc::new(source));
        self.slot = index;
        self.view = Some(Playback::new(sources, map, fps, at, probe));
        self.probe = probe;
    }
    pub(super) fn busy(&self) -> bool {
        self.pending.is_some() || self.shots.busy()
    }
    fn start(
        &mut self,
        ctx: &egui::Context,
        job: impl FnOnce() -> Result<Loaded> + Send + 'static,
    ) {
        let (tx, rx) = mpsc::channel();
        self.pending = Some(rx);
        let ctx = ctx.clone();
        std::thread::spawn(move || {
            let _ = tx.send(job());
            ctx.request_repaint();
        });
    }
}

impl Editor {
    /// 仅明确替换才重置片段。先在副本计算输出尺寸，失败时保留旧草稿及预览。
    fn replace_source(&mut self, source: Original, name: &str) -> Result<()> {
        let (info, fps, total) = metadata(&source)?;
        let mut v = make_record(&source, name, info, total)?;
        let mut root = self.root.clone();
        root["totalFrames"] = json!(total);
        root["frameRate"] = media_number(fps);
        let ws = &mut root["videoWorkspaces"][&self.task];
        ws["totalFrames"] = json!(total);
        ws["frameRate"] = media_number(fps);
        ws["currentFrame"] = json!(0);
        ws["videoClips"] = json!([v]);
        for k in ["frameMap", "frames", "deletedSourceRanges"] {
            v[k] = json!([]);
        }
        ws["video"] = v;
        video::output(&mut root, &self.task)?;
        let item = video::blank_segment(total);
        self.clips = vec![Clip {
            workspace: item.clone(),
            item,
            frames: total,
            seconds: total as f64 / fps,
            enabled: true,
        }];
        self.root = root;
        self.fps = fps;
        self.selective = false;
        self.selected = 0;
        self.cut_frame = None;
        self.reel.range = None;
        self.reel.view = None;
        self.reel.bind(
            0,
            source,
            (0..total).map(|frame| Frame { clip: 0, frame }).collect(),
            fps,
            0,
            false,
        );
        self.dirty = true;
        Ok(())
    }

    /// 用户选区两端都计入，内部统一用从零开始的半开区间。先验证所有
    /// 残留片段再提交，防止中途遇到太短的片段时留下半次编辑。
    pub(super) fn trim(&mut self, lo: usize, hi: usize, keep: bool) -> Result<()> {
        let total = self.total();
        ensure!(lo < hi && hi <= total, "请选择有效区间");
        let old = mapping(&self.root, total)?;
        let map: Vec<_> = old
            .iter()
            .enumerate()
            .filter_map(|(i, &f)| ((lo..hi).contains(&i) == keep).then_some(f))
            .collect();
        ensure!(
            map.len() >= 4 && map.len() < total,
            "裁剪后至少保留 4 帧，且不能与原片相同"
        );
        let mut offset = 0;
        let mut clips = Vec::new();
        let mut selected = 0;
        for (i, c) in self.clips.iter().enumerate() {
            let end = offset + c.frames;
            let overlap = end.min(hi).saturating_sub(offset.max(lo));
            offset = end;
            let n = if keep { overlap } else { c.frames - overlap };
            if i == self.selected {
                selected = clips.len();
            }
            if n > 0 {
                ensure!(n >= 4, "第 {} 段将不足 4 帧，请调整选区或先合并", i + 1);
                let mut copy = c.clone();
                copy.frames = n;
                copy.seconds = n as f64 / self.fps;
                clips.push(copy);
            }
        }
        let mut root = self.root.clone();
        write_map(&mut root, &self.task, &map, 0)?;
        self.root = root;
        self.selected = selected.min(clips.len() - 1);
        if clips.len() == 1 {
            self.selective = false;
            clips[0].enabled = true;
        }
        self.clips = clips;
        self.cut_frame = None;
        self.dirty = true;
        self.reel.range = None;
        if let Some(view) = &mut self.reel.view {
            view.remap(map, 0, self.fps);
            self.reel.slot = view.map[0].clip;
        }
        Ok(())
    }

    fn preview_source(&mut self, index: usize, source: Original) -> Result<()> {
        let map = mapping(&self.root, self.total())?;
        validate_source(&source, record(&self.root, index)?, &map, index, self.fps)?;
        let first = map
            .iter()
            .position(|f| f.clip == index)
            .context("该素材已从时间线上裁去")?;
        let at = self
            .reel
            .view
            .as_ref()
            .map(|v| v.cursor)
            .filter(|&i| map[i].clip == index)
            .unwrap_or(first);
        self.reel.bind(index, source, map, self.fps, at, false);
        Ok(())
    }

    /// 命令行只打开显式传入的文件，按素材表顺序关联。先全部校验，再替换当前预览。
    pub(crate) fn attach_reel(
        &mut self,
        ctx: &egui::Context,
        paths: &[std::path::PathBuf],
        probe: bool,
    ) -> Result<()> {
        ensure!(
            video::task(&self.task),
            "--director --preview 需要源视频工作区"
        );
        let map = mapping(&self.root, self.total())?;
        let slots = list(&self.root["videoClips"]).len().max(1);
        ensure!(
            paths.len() == slots,
            "请按素材表顺序提供 {slots} 个 --preview 文件"
        );
        let mut sources = Sources::new();
        for (i, path) in paths.iter().enumerate() {
            let source = local(path)?;
            validate_source(&source, record(&self.root, i)?, &map, i, self.fps)?;
            sources.insert(i, Arc::new(source));
        }
        let cursor = (self.root["videoWorkspaces"][&self.task]["currentFrame"]
            .as_u64()
            .unwrap_or(0) as usize)
            .min(map.len() - 1);
        self.reel.slot = map[cursor].clip;
        self.reel.view = Some(Playback::new(sources, map, self.fps, cursor, probe));
        self.reel.probe = probe;
        let view = self.reel.view.as_mut().unwrap();
        let until = Instant::now() + Duration::from_secs(5);
        while view.last.is_none() {
            view.update(ctx, self.fps);
            ensure!(view.error().is_empty(), "{}", view.error());
            ensure!(Instant::now() < until, "等待源视频预览超时");
            std::thread::sleep(Duration::from_millis(2));
        }
        Ok(())
    }
    pub(crate) fn verify_reel(&self) -> Result<()> {
        if self.reel.probe {
            self.reel.shots.verify()?;
            let v = self.reel.view.as_ref().context("预览已关闭")?;
            ensure!(v.frames > 1 && v.error().is_empty(), "源视频未连续播放");
            println!(
                "director_reel frames={} loops={} gap_seeks={} source_switches={} logical_frames={}",
                v.frames,
                v.loops,
                v.jumps,
                v.switches,
                v.map.len()
            );
        }
        Ok(())
    }
    pub(crate) fn poll_reel(&mut self, ctx: &egui::Context, base: Option<&str>) {
        if !video::task(&self.task) {
            return;
        }
        if self.reel.base.as_deref() != base {
            // 本地分析只依赖已选文件，重连后端不会改变来源。网络请求则不能串到新服务。
            if !self.reel.shots.local_running() {
                self.reel.pending = None;
                self.reel.shots.finish();
            }
            self.reel.base = base.map(str::to_owned);
        }
        if let Some(rx) = self.reel.pending.take() {
            match rx.try_recv() {
                Err(mpsc::TryRecvError::Empty) => {
                    self.reel.pending = Some(rx);
                    ctx.request_repaint_after(Duration::from_millis(75));
                }
                Err(_) => {
                    self.reel.shots.finish();
                    self.error = "视频处理已中断".into();
                }
                Ok(result) => {
                    self.reel.shots.finish();
                    let action = result.and_then(|job| match job {
                        Loaded::Cuts(points) => self.propose(points),
                        Loaded::Replace(source, name) => self.replace_source(source, &name),
                        Loaded::Append(source, name) => self.append_source(source, &name),
                        Loaded::Preview(index, source) => self.preview_source(index, source),
                    });
                    self.error = action.err().map_or(String::new(), |e| format!("{e:#}"));
                }
            }
        }
        if let Some(view) = &mut self.reel.view {
            // 切分、合并都会改变当前片段的边界，下一次解码前重新计算。
            if view.segment {
                let start: usize = self.clips[..self.selected].iter().map(|c| c.frames).sum();
                view.span = start..start + self.clips[self.selected].frames;
                if !view.span.contains(&view.cursor) {
                    view.seek(start, self.fps, view.playing());
                }
            } else {
                view.span = 0..view.map.len();
            }
            view.update(ctx, self.fps);
        }
    }

    /// 两处片段选择控件共用定位逻辑，移动播放头不写入时间线。
    pub(super) fn cue(&mut self) {
        if let Some(v) = &mut self.reel.view {
            let start: usize = self.clips[..self.selected].iter().map(|c| c.frames).sum();
            v.seek(start, self.fps, v.playing());
        }
    }
    pub(super) fn playhead(&self) -> Option<usize> {
        self.reel.view.as_ref().map(|v| v.cursor)
    }
    pub(super) fn reel_ui(&mut self, ui: &mut Ui) {
        let online = self.reel.base.clone();
        let video = &self.root["video"];
        let has = !text(&video["videoFile"]).is_empty();
        ui.horizontal_wrapped(|ui| {
            let pick = || {
                rfd::FileDialog::new()
                    .add_filter("H.264 视频", &["mp4", "mov", "m4v"])
                    .pick_file()
            };
            if ui
                .add_enabled(online.is_some(), egui::Button::new("上传并替换源视频…"))
                .on_hover_text("上传到当前后端，成功后重置本任务分段。取消编辑不会删除后端文件。")
                .clicked()
                && let Some(path) = pick()
            {
                let base = online.clone().unwrap();
                self.reel.start(ui.ctx(), move || {
                    upload(&base, &path).map(|(v, n)| Loaded::Replace(v, n))
                });
            }
            if !has {
                ui.weak("H.264 MP4 · 上传成功会重置本任务分段");
                return;
            }
            if ui
                .add_enabled(online.is_some(), egui::Button::new("上传并追加…"))
                .on_hover_text("追加到末尾并沿用项目帧率")
                .clicked()
                && let Some(path) = pick()
            {
                let base = online.clone().unwrap();
                self.reel.start(ui.ctx(), move || {
                    upload(&base, &path).map(|(v, n)| Loaded::Append(v, n))
                });
            }
            let clips = list(&self.root["videoClips"]);
            if clips.len() > 1 {
                egui::ComboBox::from_id_salt("director_source")
                    .selected_text(format!("素材 {} / {}", self.reel.slot + 1, clips.len()))
                    .show_ui(ui, |ui| {
                        for (i, clip) in clips.iter().enumerate() {
                            let status = if self
                                .reel
                                .view
                                .as_ref()
                                .is_some_and(|v| v.sources.contains_key(&i))
                            {
                                "已关联"
                            } else {
                                "未关联"
                            };
                            ui.selectable_value(
                                &mut self.reel.slot,
                                i,
                                format!("{}   {}   {status}", i + 1, text(&clip["fileName"])),
                            );
                        }
                    });
            }
            let index = self.reel.slot;
            let video = clips.get(index).unwrap_or(video);
            if ui
                .add_enabled(online.is_some(), egui::Button::new("读取后端视频"))
                .clicked()
            {
                let base = online.unwrap();
                let reference = video.clone();
                self.reel.start(ui.ctx(), move || {
                    fetch(&base, &reference).map(|v| Loaded::Preview(index, v))
                });
            }
            if ui
                .button("关联本地预览…")
                .on_hover_text("仅在当前编辑页预览，不上传或改写引用")
                .clicked()
                && let Some(path) = pick()
            {
                self.reel
                    .start(ui.ctx(), move || Ok(Loaded::Preview(index, local(&path)?)));
            }
            ui.weak(text(&video["fileName"]));
        });
        if self.reel.pending.is_some() && !self.reel.shots.busy() {
            ui.label("正在处理视频…");
        }
        if !has {
            return;
        }
        self.shot_buttons(ui);
        let total = self.total();
        let [mut a, mut b] = self.reel.range.unwrap_or([1, total]);
        let mut clear = false;
        if let Some(v) = &mut self.reel.view {
            // 切源期间也保留固定高度，避免不同画幅或等待解码时把播放按钮挤出鼠标下方。
            let size = vec2(ui.available_width().clamp(1., 480.), 210.);
            let (rect, _) = ui.allocate_exact_size(size, egui::Sense::hover());
            ui.painter().rect_filled(rect, 4., C::from_rgb(15, 17, 21));
            if let Some(tex) = &v.texture {
                let original = tex.resolution_vec2();
                let scale = (size.x / original.x).min(size.y / original.y);
                let dest = Rect::from_center_size(rect.center(), original * scale);
                ui.painter().image(
                    tex.id(),
                    dest,
                    Rect::from_min_max(egui::Pos2::ZERO, egui::pos2(1., 1.)),
                    C::WHITE,
                );
            }
            if !v.error().is_empty() {
                ui.colored_label(C::LIGHT_RED, v.error());
            }
            ui.horizontal_wrapped(|ui| {
                let mut pos = v.cursor + 1;
                if ui
                    .button(if v.playing() { "暂停" } else { "播放" })
                    .clicked()
                {
                    v.seek(v.cursor, self.fps, !v.playing());
                }
                if ui.button("上一帧").clicked() {
                    pos = pos.saturating_sub(1).max(1);
                }
                if ui.button("下一帧").clicked() {
                    pos = (pos + 1).min(total);
                }
                ui.add(egui::Slider::new(&mut pos, 1..=total));
                if pos != v.cursor + 1 {
                    if !v.span.contains(&(pos - 1)) {
                        v.segment = false;
                    }
                    v.seek(pos - 1, self.fps, false);
                }
                let point = v.map[v.cursor];
                ui.label(format!(
                    "/ {total}   ·   素材 {}   源帧 {}",
                    point.clip + 1,
                    point.frame + 1
                ));
                if ui.button("设入点").clicked() {
                    a = pos;
                    b = b.max(a);
                }
                if ui.button("设出点").clicked() {
                    b = pos;
                    a = a.min(b);
                }
                ui.checkbox(&mut v.segment, "循环本段");
                clear = ui.button("释放预览").clicked();
            });
        }
        if clear {
            self.reel.view = None;
        }
        let mut trim = None;
        ui.horizontal_wrapped(|ui| {
            ui.label("选区");
            ui.add(egui::DragValue::new(&mut a).range(1..=b));
            ui.label("至");
            ui.add(egui::DragValue::new(&mut b).range(a..=total));
            ui.weak(format!("共 {} 帧", b + 1 - a));
            if ui.button("保留选区").clicked() {
                trim = Some(true);
            }
            if ui.button("删除选区").clicked() {
                trim = Some(false);
            }
        });
        self.reel.range = Some([a, b]);
        if let Some(keep) = trim {
            self.error = self
                .trim(a - 1, b, keep)
                .err()
                .map_or(String::new(), |e| e.to_string());
        }
        ui.separator();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    const SOURCE: &str = "examples/timing.mp4";

    #[test]
    fn director_reel_cuts_and_vfr() -> Result<()> {
        let mut doc = crate::graph::parse(include_str!("../../examples/director-video.json"))?;
        let n = &doc["nodes"][0];
        let mut e = Editor::read(0, n)?;
        let source = media::local(Path::new(SOURCE))?.1;
        let starts = source.frame_starts.clone();
        e.replace_source(source, "timing.mp4")?;
        assert_eq!((e.total(), e.fps), (21, 8.43));
        e.split_video(10);
        e.clips[0].item["prompt"] = json!("光线变化");
        e.clips[1].item["prompt"] = json!("橙色标记");
        let before = e.root.clone();
        assert!(e.trim(2, 10, false).is_err());
        assert_eq!(before, e.root);
        e.trim(2, 20, true)?;
        e.trim(5, 11, false)?;
        e.selected = 0;
        assert_eq!((e.clips[0].frames, e.clips[1].frames), (5, 7));
        let node = e.apply(n)?.unwrap();
        let mut reopened = Editor::read(0, &node)?;
        let expected = [2, 3, 4, 5, 6, 13, 14, 15, 16, 17, 18, 19];
        assert_eq!(
            mapping(&reopened.root, 12)?
                .into_iter()
                .map(|p| p.frame)
                .collect::<Vec<_>>(),
            expected
        );
        assert_eq!(reopened.root["video"]["sourceFrameCount"], 21);
        assert_eq!(reopened.root["segments"][1]["start"], 5);
        assert_eq!(reopened.root["batchWorkspaces"], before["batchWorkspaces"]);
        doc["nodes"][0] = node;
        if let Some(folder) = std::env::var_os("BETTER_CUI_DIRECTOR_FIXTURE") {
            crate::graph::write_new_json(&Path::new(&folder).join("reel.json"), &doc)?;
        }
        // 测试片格子记录解码帧号。按实际 PTS 定位，不能把源时间轴编号
        // 误作变帧率文件里的解码次序。反向遍历会同时覆盖非连续回退。
        let ctx = egui::Context::default();
        reopened.attach_reel(&ctx, &[SOURCE.into()], false)?;
        assert!(reopened.apply(&doc["nodes"][0])?.is_none());
        let v = reopened.reel.view.as_mut().unwrap();
        for i in (0..expected.len()).rev() {
            v.seek(i, reopened.fps, false);
            let end = Instant::now() + Duration::from_secs(3);
            while v.player.as_ref().is_none_or(|p| p.frame.is_none()) {
                v.update(&ctx, reopened.fps);
                ensure!(
                    v.error().is_empty() && Instant::now() < end,
                    "选帧失败 {}",
                    v.error()
                );
                std::thread::sleep(Duration::from_millis(2));
            }
            let img = v.last.as_ref().unwrap();
            let number: usize = (0..5)
                .map(|j| usize::from(img[(46 + j * 44, 36)].r() > 140) << j)
                .sum();
            let target =
                starts.partition_point(|&pts| pts <= expected[i] as f64 / reopened.fps) - 1;
            assert_eq!(number, target, "logical {i}");
        }
        println!("director_reel vfr=12/12 logical=12 source=21 fps=8.43 segments=5,7");
        Ok(())
    }

    /// 两个切口都故意让源帧号相邻，只有核对素材编号的播放器才会切换。
    #[test]
    fn director_multisource_roundtrip() -> Result<()> {
        let mut doc = crate::graph::parse(include_str!("../../examples/director-reel.json"))?;
        let node = &doc["nodes"][0];
        let mut e = Editor::read(0, node)?;
        let ctx = egui::Context::default();
        let paths = [SOURCE.into(), "examples/timing-b.mp4".into()];
        e.attach_reel(&ctx, &paths[..1], false)?;
        e.append_source(local(&paths[1])?, "timing-b.mp4")?;
        assert_eq!((e.total(), e.fps, e.selected), (25, 8.43, 2));
        assert_eq!(e.root["videoClips"][1]["nativeFrameCount"], 16);
        assert_eq!(e.root["videoClips"][1]["sourceFrameCount"], 13);
        assert_eq!(e.root["video"]["sourceFrameCount"], 21);
        assert_eq!(
            e.clips[2].item["videoClipId"],
            e.root["videoClips"][1]["id"]
        );
        e.move_video(1)?;
        e.trim(5, 12, false)?;
        e.selected = 0;
        let edited = e.apply(node)?.unwrap();
        let mut reopened = Editor::read(0, &edited)?;
        assert_eq!(
            reopened.clips.iter().map(|c| c.frames).collect::<Vec<_>>(),
            [5, 6, 7]
        );
        let map = mapping(&reopened.root, 18)?;
        for (i, p) in map.iter().enumerate() {
            assert_eq!(
                *p,
                Frame {
                    clip: usize::from((5..11).contains(&i)),
                    frame: i + 2
                }
            );
        }
        let mut bad = reopened.root.clone();
        bad["video"]["frameMap"][5]["clip"] = json!(2);
        assert!(mapping(&bad, 18).is_err());
        bad["video"]["frameMap"][5] = json!({"clip":1,"frame":13});
        assert!(mapping(&bad, 18).is_err());
        assert!(reopened.attach_reel(&ctx, &paths[..1], false).is_err());
        assert!(
            reopened
                .attach_reel(&ctx, &[paths[1].clone(), paths[0].clone()], false)
                .is_err()
        );
        reopened.preview_source(1, local(&paths[1])?)?;
        let partial = reopened.reel.view.as_mut().unwrap();
        partial.seek(4, reopened.fps, true);
        assert!(!partial.playing() && partial.texture.is_none() && !partial.error().is_empty());
        reopened.attach_reel(&ctx, &paths, false)?;
        let v = reopened.reel.view.as_mut().unwrap();
        for (i, p) in map.iter().enumerate().rev() {
            v.seek(i, reopened.fps, false);
            let end = Instant::now() + Duration::from_secs(3);
            while v.player.as_ref().unwrap().frame.is_none() {
                v.update(&ctx, reopened.fps);
                ensure!(
                    v.error().is_empty() && Instant::now() < end,
                    "定位失败 {}",
                    v.error()
                );
                std::thread::sleep(Duration::from_millis(2));
            }
            let img = v.last.as_ref().unwrap();
            assert_eq!(img[(2, 2)].r() > 85, p.clip == 1, "错误素材 {i}");
            let number: usize = (0..5)
                .map(|j| usize::from(img[(46 + j * 44, 36)].r() > 140) << j)
                .sum();
            let target = v.sources[&p.clip]
                .frame_starts
                .partition_point(|&pts| pts <= p.frame as f64 / reopened.fps)
                - 1;
            assert_eq!(number, target, "源帧 {i}");
        }
        // 正常时钟连续播放时也应真正显示两段，并且能从末尾回到开头。
        let switches = v.switches;
        v.seek(0, reopened.fps, true);
        let end = Instant::now() + Duration::from_secs(6);
        let mut seen = [false; 3];
        while v.loops == 0 {
            v.update(&ctx, reopened.fps);
            ensure!(
                v.error().is_empty() && Instant::now() < end,
                "跨素材播放超时 {}",
                v.error()
            );
            if let Some(img) = &v.last {
                let section = if v.cursor < 5 {
                    0
                } else if v.cursor < 11 {
                    1
                } else {
                    2
                };
                assert_eq!(img[(2, 2)].r() > 85, section == 1);
                seen[section] = true;
            }
            std::thread::sleep(Duration::from_millis(3));
        }
        assert_eq!(seen, [true; 3]);
        assert_eq!(v.switches - switches, 2);
        reopened.trim(5, 11, true)?;
        let view = reopened.reel.view.as_ref().unwrap();
        assert_eq!(view.sources.len(), 1);
        assert!(view.sources.contains_key(&1));
        assert_eq!(view.map[0].clip, 1);
        doc["nodes"][0] = edited;
        if let Some(folder) = std::env::var_os("BETTER_CUI_DIRECTOR_FIXTURE") {
            crate::graph::write_new_json(&Path::new(&folder).join("multiav.json"), &doc)?;
        }
        println!(
            "director_multi mapped=18/18 segments=5,6,7 native_b=16 timeline_b=13 switches=2 loops=1 unused_released=1"
        );
        Ok(())
    }

    #[test]
    fn director_reel_sparse_and_invalid() -> Result<()> {
        let mut t = json!({"video":{"videoFile":"test.mp4","sourceFrameCount":8,"deletedSourceRanges":[[5,7],[1,3]]}});
        assert_eq!(
            mapping(&t, 4)?
                .into_iter()
                .map(|p| p.frame)
                .collect::<Vec<_>>(),
            [0, 3, 4, 7]
        );
        t["video"]["deletedSourceRanges"] = json!([[2, 4], [1, 3]]);
        assert!(mapping(&t, 4).is_err());
        t["video"]["frameMap"] = json!([7,{"videoClip":0,"frame":2},4,3]);
        assert_eq!(
            mapping(&t, 4)?
                .into_iter()
                .map(|p| p.frame)
                .collect::<Vec<_>>(),
            [7, 2, 4, 3]
        );
        t["video"]["frameMap"][0] = json!(8);
        assert!(mapping(&t, 4).is_err());
        assert!(descriptor(&json!({"videoFile":"../clip.mp4"})).is_err());
        assert!(descriptor(&json!({"videoFile":"clip.mp4 [temp]"})).is_err());
        Ok(())
    }

    #[test]
    fn director_reel_upload_and_fetch() -> Result<()> {
        let Ok(base) = std::env::var("BETTER_CUI_TEST_SERVER") else {
            return Ok(());
        };
        if base != "http://127.0.0.1:18189"
            || crate::backend::catalog(&base)?[CLASS]["python_module"]
                != "custom_nodes.better_director_fixture"
        {
            return Ok(());
        }
        let (src, name) = upload(&base, Path::new(SOURCE))?;
        let loaded = fetch(&base, &json!({"videoFile":name}))?;
        assert!(std::fs::read(&src.path)? == std::fs::read(&loaded.path)?);
        assert_eq!(loaded.frame_starts.len(), 21);
        println!("director_reel_upload bytes=match frames=21");
        let (second, name) = upload(&base, Path::new("examples/timing-b.mp4"))?;
        let copy = fetch(&base, &json!({"videoFile":name}))?;
        assert!(std::fs::read(&second.path)? == std::fs::read(&copy.path)?);
        let doc = crate::graph::parse(include_str!("../../examples/director-reel.json"))?;
        let mut editor = Editor::read(0, &doc["nodes"][0])?;
        // 从隔离服务回读实际副本，复用 UI 的异步投递路径验证追加时不会错绑主素材。
        let ctx = egui::Context::default();
        editor.poll_reel(&ctx, Some(&base));
        editor.preview_source(0, loaded)?;
        editor
            .reel
            .start(&ctx, move || Ok(Loaded::Append(copy, name)));
        assert!(editor.apply(&doc["nodes"][0]).is_err());
        let deadline = Instant::now() + Duration::from_secs(3);
        while editor.reel.busy() {
            editor.poll_reel(&ctx, Some(&base));
            ensure!(Instant::now() < deadline, "追加结果超时");
            std::thread::sleep(Duration::from_millis(2));
        }
        assert_eq!(editor.total(), 25);
        let view = editor.reel.view.as_ref().unwrap();
        assert_eq!(view.sources.len(), 2);
        assert_eq!(view.map[view.cursor], Frame { clip: 1, frame: 0 });
        println!("director_multi_upload bytes=match frames=16 async_bind=2");
        Ok(())
    }
}

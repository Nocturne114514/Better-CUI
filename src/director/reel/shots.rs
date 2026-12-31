//! H3 分镜。后端路径复用插件已有的 detect_shots 协议，离线路径仅分析
//! 用户主动关联的素材。两条路径都先生成候选切点，确认前不改写编辑草稿。
use super::*;
use std::{
    collections::{BTreeMap, BTreeSet},
    sync::atomic::{AtomicBool, AtomicUsize, Ordering},
};

#[derive(Default)]
struct Progress {
    stop: AtomicBool,
    decoded: AtomicUsize,
}

pub(super) struct Running {
    progress: Arc<Progress>,
    total: usize,
}
impl Drop for Running {
    fn drop(&mut self) {
        self.progress.stop.store(true, Ordering::Relaxed);
    }
}

#[derive(Default)]
pub(super) struct Shots {
    running: Option<Running>,
    proposal: Option<Vec<Clip>>,
    equal: Option<usize>,
    launch: bool,
    expected: bool,
}
impl Shots {
    pub(super) fn busy(&self) -> bool {
        self.running.is_some() || self.proposal.is_some()
    }
    pub(super) fn local_running(&self) -> bool {
        self.running.as_ref().is_some_and(|run| run.total > 0)
    }
    pub(super) fn verify(&self) -> Result<()> {
        if self.expected {
            let result = self.proposal.as_ref().context("本地分镜未完成")?;
            println!(
                "director_shots pending_confirmation=true lengths={:?}",
                result.iter().map(|c| c.frames).collect::<Vec<_>>()
            );
        }
        Ok(())
    }
    pub(super) fn finish(&mut self) {
        self.running = None;
    }
}

/// 与原版 getClipLogicalRanges 保持相同的首末逻辑位置。同一素材可重用，
/// 后端只接收一条记录，所有真正的切源边界在本地单独保护。
fn request(root: &V, fps: f64, map: &[Frame]) -> Result<V> {
    let mut ranges = BTreeMap::new();
    for (i, p) in map.iter().enumerate() {
        ranges.entry(p.clip).or_insert((i, i + 1)).1 = i + 1;
    }
    let mut clips = Vec::new();
    for (index, (start, end)) in ranges {
        let clip = record(root, index)?;
        descriptor(clip)?;
        let native = clip
            .get("nativeFps")
            .or_else(|| clip.get("native_fps"))
            .and_then(V::as_f64)
            .filter(|n| *n > 0.);
        clips.push(
            json!({"videoFile":clip["videoFile"],"subfolder":text(&clip["subfolder"]),
            "type":"input","logicalStart":start,"logicalEnd":end,"nativeFps":native}),
        );
    }
    Ok(
        json!({"clips":clips,"frameRate":fps,"totalFrames":map.len(),"sensitivity":"medium","minShotFrames":12}),
    )
}

/// 插件对跳过素材的情况也可能返回 HTTP 200。不能将不完整结果当作“全片只有一镜”。
fn parse_reply(data: &V, total: usize) -> Result<Vec<usize>> {
    if let Some(warning) = list(&data["warnings"]).first() {
        anyhow::bail!(
            "后端分镜未完成 · {}",
            text(warning).chars().take(180).collect::<String>()
        );
    }
    let cuts = data["cutFrames"].as_array().context("后端未返回切点列表")?;
    ensure!(
        (2..=total + 1).contains(&cuts.len())
            && cuts.first() == Some(&json!(0))
            && cuts.last() == Some(&json!(total)),
        "切点范围与时间线不符"
    );
    let mut out = Vec::new();
    for point in cuts {
        let p = point
            .as_u64()
            .filter(|&x| x <= total as u64)
            .context("后端返回无效帧号")? as usize;
        ensure!(out.last().is_none_or(|x| *x < p), "切点重复或顺序无效");
        out.push(p);
    }
    Ok(out)
}

fn remote(base: &str, body: V) -> Result<Vec<usize>> {
    let total = body["totalFrames"].as_u64().context("缺少总帧数")? as usize;
    let mut response = crate::backend::http()
        .post(format!("{base}/minimax/director/detect_shots"))
        .config()
        .timeout_global(Some(Duration::from_secs(300)))
        .build()
        .send_json(body)
        .context("调用后端分镜失败，请检查插件与 PySceneDetect，或用本地分镜")?;
    let data: V = response
        .body_mut()
        .with_config()
        .limit(1 << 20)
        .read_json()?;
    parse_reply(&data, total)
}

/// 用 OpenCV 的 HSV 刻度计算帧间平均差。仅保存上一张缩小画面的颜色，
/// 便于检测较长视频。解码器、缩小和颜色取整与后端不同，临界切点可能不同。
fn hsv(pixel: &C) -> [u8; 3] {
    let [r, g, b] = [pixel.r(), pixel.g(), pixel.b()].map(i32::from);
    let v = r.max(g).max(b);
    let d = v - r.min(g).min(b);
    if d == 0 {
        return [0, 0, v as u8];
    }
    let hue = if v == r {
        g - b
    } else if v == g {
        b - r + 2 * d
    } else {
        r - g + 4 * d
    };
    let h = ((hue * 30) as f32 / d as f32).round() as i32;
    [
        h.rem_euclid(180) as u8,
        ((d * 255 + v / 2) / v) as u8,
        v as u8,
    ]
}

/// 以相邻四个分数作局部基线。中心帧需同时有明显的绝对变化和至少三倍的
/// 相对变化。与 PySceneDetect 0.6.7.1 一样，得到后两帧之后才确认中心切点。
fn detect(source: &Original, progress: &Progress) -> Result<Vec<f64>> {
    let mut previous = Vec::<[u8; 3]>::new();
    let mut scores = [0.; 5];
    let mut cuts = Vec::new();
    let mut last = 0;
    let mut decoded = 0;
    media::scan_avc(&source.path, &progress.stop, |img| {
        let pixels = img.pixels();
        let mut sum = 0u64;
        if previous.is_empty() {
            previous.extend(pixels.iter().map(hsv));
        } else {
            for (old, pixel) in previous.iter_mut().zip(pixels) {
                let new = hsv(pixel);
                for c in 0..3 {
                    sum += u64::from(old[c].abs_diff(new[c]));
                }
                *old = new;
            }
        }
        scores.rotate_left(1);
        scores[4] = sum as f64 / (3 * pixels.len()) as f64;
        let i = decoded;
        if i >= 4
            && i - last >= 12
            && scores[2] >= 15.
            && scores[2] * 4. >= 3. * (scores[0] + scores[1] + scores[3] + scores[4])
        {
            last = i - 2;
            cuts.push(source.frame_starts[last]);
        }
        decoded += 1;
        progress.decoded.fetch_add(1, Ordering::Relaxed);
    })?;
    ensure!(!progress.stop.load(Ordering::Relaxed), "分镜已取消");
    ensure!(decoded == source.frame_starts.len(), "未能解码全部帧");
    Ok(cuts)
}

/// 每份源素材只解码一次。按显示时间把切点投影回当前映射，适用于裁剪、
/// 反复引用同一素材及变帧率时间戳。已经被裁掉的镜头不会重新加入工作流。
fn local_cuts(
    sources: &Sources,
    map: &[Frame],
    fps: f64,
    progress: &Progress,
) -> Result<Vec<usize>> {
    let mut boundaries = BTreeMap::new();
    for (&index, original) in sources {
        boundaries.insert(index, detect(original, progress)?);
    }
    let mut cuts = vec![0];
    for (i, pair) in map.windows(2).enumerate() {
        let [a, b] = [pair[0], pair[1]];
        if a.clip != b.clip {
            continue;
        }
        let table = boundaries.get(&a.clip).context("素材未关联")?;
        let shot = |p: Frame| table.partition_point(|t| *t <= p.frame as f64 / fps + 1e-9);
        let next = i + 1;
        if shot(a) != shot(b) && next - cuts.last().unwrap() >= 12 && map.len() - next >= 12 {
            cuts.push(next);
        }
    }
    cuts.push(map.len());
    Ok(cuts)
}

impl Editor {
    /// 素材交界及运行选区的开关必须保留。普通切点若离强制边界不足四帧，
    /// 舍弃普通切点，避免移动交界或截掉末帧。无法满足最短段长时保留原稿。
    pub(super) fn propose(&mut self, cuts: Vec<usize>) -> Result<()> {
        let total = self.total();
        ensure!(total >= 8, "分镜至少需要 8 帧");
        let map = mapping(&self.root, total)?;
        let mut points = BTreeSet::from([0, total]);
        for (i, pair) in map.windows(2).enumerate() {
            if pair[0].clip != pair[1].clip {
                points.insert(i + 1);
            }
        }
        if self.selective {
            let mut at = 0;
            for pair in self.clips.windows(2) {
                at += pair[0].frames;
                if pair[0].enabled != pair[1].enabled {
                    points.insert(at);
                }
            }
        }
        for cut in cuts {
            ensure!(cut <= total, "切点越界");
            if cut > 0
                && cut < total
                && cut - points.range(..=cut).next_back().unwrap() >= 4
                && points.range(cut..).next().unwrap() - cut >= 4
            {
                points.insert(cut);
            }
        }
        ensure!(points.len() <= 4097, "分镜超过 4096 段");
        let mut proposed = Vec::new();
        let mut start = 0;
        let mut index = 0;
        let mut end = self.clips[0].frames;
        let mut bytes = 0;
        for limit in points.into_iter().skip(1) {
            ensure!(limit - start >= 4, "素材交界处不足 4 帧，无法安全分镜");
            while start >= end {
                index += 1;
                end += self.clips[index].frames;
            }
            // 按新段起点继承已有提示词和引用。保留其他插件字段和当前运行选择。
            let mut c = self.clips[index].clone();
            c.frames = limit - start;
            c.seconds = c.frames as f64 / self.fps;
            let id = fresh_id();
            for item in [&mut c.item, &mut c.workspace] {
                item["id"] = id.clone();
                item["start"] = json!(start);
                item["length"] = json!(c.frames);
                item["frameCount"] = json!(c.frames);
                bytes += item.to_string().len();
            }
            ensure!(bytes <= 8 * 1024 * 1024, "分镜数据超过 8 MiB");
            proposed.push(c);
            start = limit;
        }
        self.reel.shots.proposal = Some(proposed);
        Ok(())
    }

    fn accept_shots(&mut self) {
        let Some(segments) = self.reel.shots.proposal.take() else {
            return;
        };
        self.clips = segments;
        self.selected = 0;
        self.cut_frame = None;
        self.drag = None;
        if self.clips.len() == 1 {
            self.selective = false;
            self.clips[0].enabled = true;
        }
        self.cue();
        self.dirty = true;
    }

    /// 静态截图没有事件循环，直接完成分析。交互和显存探针等窗口开始绘制后
    /// 再启动后台扫描，确保首帧先显示、测量也包含分析过程。
    pub(crate) fn prepare_shots(&mut self, snapshot: bool) -> Result<()> {
        let view = self.reel.view.as_ref().context("请先关联视频")?;
        if snapshot {
            let cuts = local_cuts(&view.sources, &view.map, self.fps, &Progress::default())?;
            self.propose(cuts)?;
        } else {
            self.reel.shots.launch = true;
            self.reel.shots.expected = self.reel.probe;
        }
        Ok(())
    }
    #[cfg(test)]
    pub(crate) fn pending_shots(&self) -> bool {
        self.reel.shots.running.is_some()
    }

    fn scan_shots(&mut self, ctx: &egui::Context, backend: bool) -> Result<()> {
        let total = self.total();
        ensure!(total >= 8, "分镜至少需要 8 帧");
        let map = mapping(&self.root, total)?;
        let fps = self.fps;
        let progress = Arc::new(Progress::default());
        let mut count = 0;
        if backend {
            let base = self.reel.base.clone().context("后端未连接")?;
            let body = request(&self.root, fps, &map)?;
            self.reel
                .start(ctx, move || remote(&base, body).map(Loaded::Cuts));
        } else {
            let view = self
                .reel
                .view
                .as_ref()
                .context("请先关联本地素材或读取后端视频")?;
            let mut sources = Sources::new();
            for index in map.iter().map(|p| p.clip).collect::<BTreeSet<_>>() {
                let original = view
                    .sources
                    .get(&index)
                    .with_context(|| format!("请先关联素材 {}", index + 1))?;
                count += original.frame_starts.len();
                sources.insert(index, original.clone());
            }
            let work = progress.clone();
            self.reel.start(ctx, move || {
                local_cuts(&sources, &map, fps, &work).map(Loaded::Cuts)
            });
        }
        self.reel.shots.running = Some(Running {
            progress,
            total: count,
        });
        Ok(())
    }

    pub(super) fn shot_buttons(&mut self, ui: &mut Ui) {
        if self.total() < 8 {
            return;
        }
        ui.horizontal_wrapped(|ui| {
            let mut result = Ok(());
            if ui
                .button("本地分镜")
                .on_hover_text("使用进程内 CPU 分析已关联的视频，预览切点后再决定是否采用")
                .clicked()
            {
                result = self.scan_shots(ui.ctx(), false);
            }
            if ui
                .add_enabled(self.reel.base.is_some(), egui::Button::new("后端分镜"))
                .on_hover_text("请求当前后端用 PySceneDetect 分析输入目录中的视频，不上传本地副本")
                .clicked()
            {
                result = self.scan_shots(ui.ctx(), true);
            }
            ui.separator();
            let total = self.total();
            let max = (total / 4).min(4096);
            let mut count = self.reel.shots.equal.unwrap_or(2).clamp(2, max);
            ui.add(
                egui::DragValue::new(&mut count)
                    .range(2..=max)
                    .suffix(" 段"),
            );
            self.reel.shots.equal = Some(count);
            if ui
                .button("等分")
                .on_hover_text("保留素材交界，实际分段数可能变化")
                .clicked()
            {
                let points = (1..count)
                    .map(|i| (i * total + count / 2) / count)
                    .collect();
                result = self.propose(points);
            }
            if let Err(error) = result {
                self.error = format!("{error:#}");
            } else if self.reel.shots.busy() {
                self.error.clear();
            }
        });
    }

    /// 控件位于被锁定的编辑区域外。取消会丢弃接收端并通知本地解码线程退出。
    /// HTTP 已送出后只能忽略结果，不会取消其他后端任务。
    pub(in crate::director) fn shot_status(&mut self, ui: &mut Ui) {
        if std::mem::take(&mut self.reel.shots.launch)
            && let Err(e) = self.scan_shots(ui.ctx(), false)
        {
            self.error = format!("{e:#}");
        }
        if let Some(run) = &self.reel.shots.running {
            let total = run.total;
            let done = run.progress.decoded.load(Ordering::Relaxed);
            let cancel = ui
                .horizontal_wrapped(|ui| {
                    if total == 0 {
                        ui.label("正在等待后端分镜…");
                    } else {
                        ui.label(format!("本地分镜   {done} / {total} 帧"));
                    }
                    ui.button("取消分析").clicked()
                })
                .inner;
            if cancel {
                self.reel.pending = None;
                self.reel.shots.finish();
            }
        }
        if let Some(segments) = &self.reel.shots.proposal {
            let lengths = segments
                .iter()
                .take(10)
                .map(|c| c.frames.to_string())
                .collect::<Vec<_>>()
                .join("、");
            let mut accept = false;
            let mut dismiss = false;
            ui.horizontal_wrapped(|ui| {
                ui.label(format!(
                    "候选 {} 段   ·   {}{} 帧",
                    segments.len(),
                    lengths,
                    if segments.len() > 10 { "…" } else { "" }
                ));
                ui.weak("按新段起点继承提示词，原分段将被替换");
                accept = ui.button("采用分镜").clicked();
                dismiss = ui.button("放弃分镜").clicked();
            });
            if accept {
                self.accept_shots();
            }
            if dismiss {
                self.reel.shots.proposal = None;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    const DEMO: &str = "examples/shot-demo.mp4";
    fn sample() -> Result<V> {
        let mut doc = crate::graph::parse(include_str!("../../../examples/director-video.json"))?;
        let node = &doc["nodes"][0];
        let mut e = Editor::read(0, node)?;
        e.replace_source(local(Path::new(DEMO))?, "shot-demo.mp4")?;
        e.clips[0].item["prompt"] = json!("移动的白色方块");
        doc["nodes"][0] = e.apply(node)?.unwrap();
        Ok(doc)
    }

    #[test]
    fn director_shots_detect_and_compare() -> Result<()> {
        let doc = sample()?;
        let node = &doc["nodes"][0];
        let ctx = egui::Context::default();
        let mut e = Editor::read(0, node)?;
        e.attach_reel(&ctx, &[DEMO.into()], false)?;
        let original = e.root.clone();
        let view = e.reel.view.as_ref().unwrap();
        let progress = Progress::default();
        let points = local_cuts(&view.sources, &view.map, e.fps, &progress)?;
        assert_eq!(progress.decoded.load(Ordering::Relaxed), 72);
        assert_eq!(points, [0, 20, 44, 72]);
        // 只在明确启用测试路由时上传仓库合成片。日常服务和用户文件不参与。
        if std::env::var("BETTER_CUI_SHOT_DETECT").as_deref() == Ok("1") {
            let base = std::env::var("BETTER_CUI_TEST_SERVER")?;
            ensure!(
                base == "http://127.0.0.1:18189"
                    && crate::backend::catalog(&base)?[CLASS]["python_module"]
                        == "custom_nodes.better_director_fixture",
                "需要隔离分镜服务"
            );
            let (_, name) = upload(&base, Path::new(DEMO))?;
            assert_eq!(name, "shot-demo.mp4");
            let body = request(&e.root, e.fps, &view.map)?;
            let result = remote(&base, body.clone())?;
            assert_eq!(points, result);
            println!("director_shots server=PySceneDetect response=0,20,44,72 native=match");
        }
        let mut cases = vec![doc.clone()];
        for cuts in [points, vec![0, 24, 48, 72]] {
            let mut editor = Editor::read(0, node)?;
            editor.propose(cuts)?;
            assert!(editor.apply(node).is_err());
            assert_eq!(editor.root, original);
            editor.accept_shots();
            let out = editor.apply(node)?.unwrap();
            let result = Editor::read(0, &out)?;
            assert_eq!(result.clips.len(), 3);
            for c in result.clips {
                assert_eq!(c.item["prompt"], "移动的白色方块");
            }
            assert_eq!(result.root["video"], original["video"]);
            let mut saved = doc.clone();
            saved["nodes"][0] = out;
            cases.push(saved);
        }
        if let Some(folder) = std::env::var_os("BETTER_CUI_DIRECTOR_FIXTURE") {
            crate::graph::write_new_json(
                &Path::new(&folder).join("shotcut.json"),
                &V::Array(cases),
            )?;
        }
        // 重新定位源片中部的裁切点。切去前 4 帧后，切点也要前移 4 帧。
        e.trim(4, 72, true)?;
        let view = e.reel.view.as_ref().unwrap();
        assert_eq!(
            local_cuts(&view.sources, &view.map, e.fps, &Progress::default())?,
            [0, 16, 40, 68]
        );
        println!("director_shots local=0,20,44,72 cropped=0,16,40,68 frames=72 coverage=full");
        Ok(())
    }

    #[test]
    fn director_shots_seams_cancel_and_invalid() -> Result<()> {
        let doc = crate::graph::parse(include_str!("../../../examples/director-multi.json"))?;
        let node = &doc["nodes"][0];
        let mut e = Editor::read(0, node)?;
        let map = mapping(&e.root, e.total())?;
        let body = request(&e.root, e.fps, &map)?;
        assert_eq!(body["clips"][0]["logicalStart"], 0);
        assert_eq!(body["clips"][0]["logicalEnd"], 18);
        assert_eq!(body["clips"][1]["logicalStart"], 5);
        assert_eq!(body["clips"][1]["logicalEnd"], 11);
        e.propose(vec![0, 4, 9, 12, 18])?;
        let proposal = e.reel.shots.proposal.as_ref().unwrap();
        assert_eq!(
            proposal.iter().map(|c| c.frames).collect::<Vec<_>>(),
            [5, 6, 7]
        );
        e.reel.shots.proposal = None;
        assert!(e.apply(node)?.is_none());
        let progress = Arc::new(Progress::default());
        drop(Running {
            progress: progress.clone(),
            total: 72,
        });
        assert!(detect(&local(Path::new(DEMO))?, &progress).is_err());
        assert_eq!(progress.decoded.load(Ordering::Relaxed), 0);
        for data in [
            json!({"cutFrames":[0,18],"warnings":["skip"]}),
            json!({"cutFrames":[0,20]}),
            json!({"cutFrames":[0,5,5,18]}),
            json!({"cutFrames":[0,-1,18]}),
            json!({}),
        ] {
            assert!(parse_reply(&data, 18).is_err());
        }
        Ok(())
    }
}

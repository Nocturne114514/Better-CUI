//! 原生视频剪辑与裁剪。优先读已有预览，显式请求时才运行一份临时副本。
//! 自己已经被剪裁的结果不能充当上游原片，否则第二次修改会重复扣除起点或像素偏移。
use super::*;
use crate::{boxes, gallery::Original, media::Player, video_edit};
use egui::{Rect, Sense, StrokeKind, TextureHandle, Vec2, pos2};
use std::sync::Arc;
mod request;

pub(super) struct Editor {
    tab: u64,
    scope: Option<usize>,
    idx: usize,
    original: V,
    draft: V,
    field: &'static str,
    source: Option<Arc<Original>>,
    origin: String,
    ask: bool,
    submit: bool,
    waiting: Option<u64>,
    online: bool,
    loading: bool,
    notice: String,
    player: Option<Player>,
    texture: Option<TextureHandle>,
    frame: Rect,
    hold: Option<boxes::Hold>,
    range: Rect,
    edge: Option<usize>,
    error: String,
    frames: usize,
    decoded: usize,
    demo: bool,
}

fn size(o: &Original) -> Vec2 {
    vec2(o.size[0] as f32, o.size[1] as f32)
}

/// 与核心 normalize_crop_rect 一致，按偶数像素对齐并裁到视频范围内。
/// 无效或整幅区域表示直通。读取已有文件时只用于显示，原参数继续原样保存。
fn region(v: &V, sz: Vec2) -> Option<Rect> {
    let mut p = pos2(num(&v["x"]), num(&v["y"]));
    let mut wh = vec2(num(&v["width"]), num(&v["height"]));
    for i in 0..2 {
        p[i] = p[i].min(sz[i] - 1.).max(0.).floor();
        p[i] -= p[i] % 2.;
        wh[i] = wh[i].min(sz[i] - p[i]);
    }
    if p == Pos2::ZERO && wh == sz {
        return None;
    }
    wh = (wh / 2.).floor() * 2.;
    (wh.min_elem() > 0.).then(|| Rect::from_min_size(p, wh))
}

/// 0 时长表示一直到片尾。拖动和单步选帧优先使用实际时间戳，避免把变帧率视频
/// 强制按平均帧长切割。右端是开区间，因此允许落在媒体结束时刻。
fn boundary(o: &Original, t: f64) -> f64 {
    let info = o.media.unwrap();
    let t = t.clamp(0., info.seconds);
    if o.frame_starts.is_empty() {
        return ((t * info.fps).round() / info.fps).clamp(0., info.seconds);
    }
    let i = o.frame_starts.partition_point(|&x| x < t);
    let before = o
        .frame_starts
        .get(i.saturating_sub(1))
        .copied()
        .unwrap_or_default();
    let after = o.frame_starts.get(i).copied().unwrap_or(info.seconds);
    if t - before < after - t {
        before
    } else {
        after
    }
}

impl Editor {
    pub(super) fn may_leave(&self) -> bool {
        self.original == self.draft
            || rfd::MessageDialog::new()
                .set_title("视频编辑")
                .set_description("放弃未应用的剪辑或裁剪？")
                .set_buttons(rfd::MessageButtons::YesNo)
                .show()
                == rfd::MessageDialogResult::Yes
    }
    pub(super) fn verify(&self, a: &App) -> Result<()> {
        ensure!(
            self.frames > 0
                && self.original == self.draft
                && a.doc == a.saved
                && a.serial == 0
                && self.texture.is_some(),
            "视频编辑页未显示或工作流已改变"
        );
        ensure!(
            !self.demo || self.frames < 10 || self.decoded > 1,
            "回放没有解码多帧"
        );
        println!(
            "video_edit={} frames={} decoded={} unchanged=true submitted={}",
            self.field,
            self.frames,
            self.decoded,
            u8::from(self.demo)
        );
        Ok(())
    }
    fn render(&mut self, ui: &mut Ui) {
        let Some(player) = self.player.as_mut() else {
            return;
        };
        let previous = player.frame.clone();
        player.update(ui.ctx());
        if let Some(frame) = &player.frame
            && previous.as_ref().is_none_or(|old| !Arc::ptr_eq(old, frame))
        {
            let pixels = egui::ImageData::Color(frame.clone());
            // 初始句柄与图库缩略图共享，只能读。首个解码帧创建编辑器自己的纹理。
            if self.decoded > 0
                && let Some(t) = &mut self.texture
            {
                t.set(pixels, egui::TextureOptions::LINEAR);
            } else {
                self.texture = Some(ui.ctx().load_texture(
                    "video-edit",
                    pixels,
                    egui::TextureOptions::LINEAR,
                ));
            }
            self.decoded += 1;
        }
    }
    fn surface(&mut self, ui: &mut Ui) {
        let (area, _) = ui.allocate_exact_size(ui.available_size(), Sense::hover());
        let paint = ui.painter().with_clip_rect(area);
        paint.rect_filled(area, 7., C::from_rgb(11, 14, 20));
        let Some(o) = &self.source else {
            paint.text(
                area.center(),
                egui::Align2::CENTER_CENTER,
                "尚无匹配的原片预览",
                egui::FontId::proportional(15.),
                C::LIGHT_GRAY,
            );
            return;
        };
        let sz = size(o);
        let frame = boxes::fit(area.shrink(14f32.min(area.size().min_elem() * 0.2)), sz);
        if let Some(t) = &self.texture {
            paint.image(
                t.id(),
                frame,
                Rect::from_min_max(Pos2::ZERO, pos2(1., 1.)),
                C::WHITE,
            );
        }
        if self.frame != frame {
            self.hold = None;
            self.frame = frame;
        }
        if self.field != "crop" {
            return;
        }
        let v = &mut self.draft["widgets_values"][0]["crop"];
        let mut crop = region(v, sz);
        let r = ui.interact(frame, ui.scope_id().with("crop"), Sense::drag());
        if r.hovered() {
            ui.ctx().set_cursor_icon(egui::CursorIcon::Crosshair);
        }
        if r.drag_started()
            && let Some(p) = ui.input(|i| i.pointer.press_origin())
        {
            self.hold = boxes::Hold::region(frame, sz, p, crop);
        }
        if ui.input(|i| !i.focused || i.key_pressed(Key::Escape)) {
            self.hold = None;
        }
        if let Some(h) = self.hold
            && let Some(p) = ui.input(|i| i.pointer.interact_pos())
        {
            let mut next = v.clone();
            boxes::set_bounds(&mut next, h.preview(p, false));
            let candidate = region(&next, sz);
            if let Some(valid) = candidate {
                crop = candidate;
                if r.drag_stopped() {
                    boxes::set_bounds(v, valid);
                }
            } else if h.preview(p, false).size().round() == sz {
                crop = None;
                if r.drag_stopped() {
                    for k in ["x", "y", "width", "height"] {
                        v[k] = json!(0);
                    }
                }
            }
        }
        if r.drag_stopped() {
            self.hold = None;
        }
        if let Some(c) = crop {
            let rect = Rect::from_min_size(
                frame.min + c.min.to_vec2() / sz * frame.size(),
                c.size() / sz * frame.size(),
            );
            for (a, b) in [
                (frame.min, pos2(frame.right(), rect.top())),
                (pos2(frame.left(), rect.bottom()), frame.max),
                (pos2(frame.left(), rect.top()), rect.left_bottom()),
                (rect.right_top(), pos2(frame.right(), rect.bottom())),
            ] {
                paint.rect_filled(Rect::from_min_max(a, b), 0., C::from_black_alpha(165));
            }
            paint.rect_stroke(rect, 0., (2., C::WHITE), StrokeKind::Inside);
            for p in [
                rect.left_top(),
                rect.right_top(),
                rect.left_bottom(),
                rect.right_bottom(),
                rect.left_center(),
                rect.right_center(),
                rect.center_top(),
                rect.center_bottom(),
            ] {
                paint.rect_filled(Rect::from_center_size(p, Vec2::splat(9.)), 2., BLUE);
            }
        }
    }
    fn timeline(&mut self, ui: &mut Ui) {
        let (Some(o), Some(player)) = (&self.source, &mut self.player) else {
            return;
        };
        let seconds = o.media.unwrap().seconds;
        let v = &mut self.draft["widgets_values"][0]["trim"];
        // 手柄在按下时锁定。拖过中点或播放器重绘都不能让同一次拖动切换端点。
        let (track, _) = ui.allocate_exact_size(vec2(ui.available_width(), 32.), Sense::hover());
        let r = ui.interact(
            track,
            ui.scope_id().with("video-range"),
            Sense::click_and_drag(),
        );
        self.range = track.shrink2(vec2(8., 3.));
        let bar = self.range;
        let x = |t: f64| bar.left() + bar.width() * (t / seconds).clamp(0., 1.) as f32;
        let mut start = v["start_time"]
            .as_f64()
            .unwrap_or_default()
            .clamp(0., seconds);
        let duration = v["duration"].as_f64().unwrap_or_default();
        let mut end = if duration > 0. {
            (start + duration).min(seconds)
        } else {
            seconds
        };
        if r.hovered() {
            ui.ctx().set_cursor_icon(egui::CursorIcon::ResizeHorizontal);
        }
        if self.edge.is_none()
            && (r.is_pointer_button_down_on() || r.drag_started() || r.clicked())
            && let Some(p) = ui.input(|i| i.pointer.press_origin().or(i.pointer.interact_pos()))
        {
            self.edge = Some(usize::from(p.x > (x(start) + x(end)) * 0.5));
        }
        let released = ui.input(|i| !i.pointer.primary_down());
        if ui.input(|i| !i.focused) {
            self.edge = None;
        }
        if let Some(edge) = self.edge
            && let Some(p) = ui.input(|i| i.pointer.interact_pos())
        {
            let t = boundary(o, ((p.x - bar.left()) / bar.width()) as f64 * seconds);
            if edge == 0 && t < end {
                start = t;
            }
            if edge == 1 && t > start {
                end = t;
            }
            if end > start {
                v["start_time"] = json!(start);
                v["duration"] = json!(if end >= seconds { 0. } else { end - start });
                if released {
                    // 选片尾时展示最后一帧内容，避免跳到片段之后。
                    let at = if edge == 0 {
                        start
                    } else {
                        let idx = o.frame_starts.partition_point(|&x| x < end - 1e-8);
                        o.frame_starts
                            .get(idx.saturating_sub(1))
                            .copied()
                            .unwrap_or_else(|| (end - 1. / o.media.unwrap().fps).max(start))
                    };
                    player.playing = false;
                    player.seek(at);
                }
            }
        }
        if released {
            self.edge = None;
        }
        let p = ui.painter();
        p.rect_filled(bar, 4., C::from_rgb(41, 48, 61));
        p.rect_filled(
            Rect::from_min_max(pos2(x(start), bar.top()), pos2(x(end), bar.bottom())),
            3.,
            C::from_rgb(38, 101, 158),
        );
        for x in [x(start), x(end)] {
            p.rect_filled(
                Rect::from_center_size(pos2(x, bar.center().y), vec2(10., 30.)),
                3.,
                BLUE,
            );
        }
        let play = x(player.position());
        p.vline(play, bar.y_range(), (2., C::WHITE));
    }
    fn settings(&mut self, ui: &mut Ui) {
        let trim = self.field == "trim";
        ui.heading(if trim { "时间范围" } else { "裁剪区域" });
        if self.waiting.is_some() {
            ui.spinner();
            ui.label(&self.notice);
            ui.weak("返回画布后任务继续，可在任务面板取消。");
        } else if self.loading {
            ui.spinner();
            ui.weak("正在读取节点目录…");
        } else if self.ask {
            ui.colored_label(
                C::LIGHT_YELLOW,
                "只运行本节点和上游一次。上游模型和保存节点也会执行。",
            );
            ui.weak("完整工作流副本会随请求发往当前后端，历史中保留未剪裁的版本。");
            ui.horizontal_wrapped(|ui| {
                if ui.button("确认运行一次").clicked() {
                    self.ask = false;
                    self.submit = true;
                }
                if ui.button("取消请求").clicked() {
                    self.ask = false;
                }
            });
        } else if ui
            .add_enabled(self.online, Button::new("生成原片预览…"))
            .on_disabled_hover_text("请先连接后端、选择具体实例并等待当前提交结束。")
            .clicked()
        {
            self.ask = true;
        }
        ui.add_space(6.);
        if let Some(s) = &self.source {
            ui.colored_label(BLUE, &self.origin);
            let info = s.media.unwrap();
            ui.label(format!(
                "原片  {} × {}  ·  {:.3} 秒",
                s.size[0], s.size[1], info.seconds
            ));
            ui.weak(format!(
                "{:.3} fps   ·   {}",
                info.fps,
                if info.variable {
                    "可变帧率"
                } else {
                    "固定帧率"
                }
            ));
        }
        ui.separator();
        ui.add_space(6.);
        let v = &mut self.draft["widgets_values"][0][self.field];
        if trim {
            for (k, name) in [("start_time", "起点"), ("duration", "时长")] {
                let mut t = v[k].as_f64().unwrap_or_default();
                ui.horizontal(|ui| {
                    ui.label(name);
                    if ui
                        .add(
                            egui::DragValue::new(&mut t)
                                .range(0.0..=1e7)
                                .speed(0.01)
                                .max_decimals(6)
                                .suffix(" 秒"),
                        )
                        .changed()
                    {
                        v[k] = json!(t);
                    }
                });
            }
            ui.weak("时长为 0 时保留到片尾。");
            if let Some(player) = self.player.as_mut() {
                let at = player.position();
                ui.horizontal_wrapped(|ui| {
                    if ui.button("设为起点").clicked() {
                        let end =
                            v["start_time"].as_f64().unwrap() + v["duration"].as_f64().unwrap();
                        v["start_time"] = json!(at);
                        if v["duration"].as_f64() != Some(0.) {
                            v["duration"] = json!((end - at).max(0.));
                        }
                    }
                    if ui
                        .add_enabled(
                            at > v["start_time"].as_f64().unwrap(),
                            Button::new("设为终点"),
                        )
                        .clicked()
                    {
                        v["duration"] = json!(at - v["start_time"].as_f64().unwrap());
                    }
                });
            }
            let mut strict = self.draft["widgets_values"][1] == true;
            if ui.checkbox(&mut strict, "严格时长").changed() {
                self.draft["widgets_values"][1] = json!(strict);
            }
            ui.weak("滑动蓝色选区的两端按帧定位。终点帧不包含在片段内。播放条可查看整段原片。");
        } else {
            for (k, name) in [
                ("x", "左侧"),
                ("y", "顶部"),
                ("width", "宽度"),
                ("height", "高度"),
            ] {
                let mut val = v[k].as_u64().unwrap_or_default();
                ui.horizontal(|ui| {
                    ui.label(name);
                    if ui
                        .add(
                            egui::DragValue::new(&mut val)
                                .range(0..=i32::MAX)
                                .speed(2.)
                                .suffix(" px"),
                        )
                        .changed()
                    {
                        v[k] = json!(val);
                    }
                });
            }
            ui.weak("在画面上拖出区域。拖动内部移动，拖动边和角缩放。宽或高为 0 时保留整幅。");
            if let Some(o) = &self.source {
                if let Some(r) = region(v, size(o)) {
                    ui.label(format!(
                        "实际范围  ({:.0}, {:.0})   {:.0} × {:.0}",
                        r.left(),
                        r.top(),
                        r.width(),
                        r.height()
                    ));
                } else {
                    ui.label("实际范围  完整画幅");
                }
                ui.weak("后端会限制到画面内，并向下对齐到偶数像素。");
            }
        }
        ui.add_space(12.);
        if ui
            .button(if trim {
                "恢复完整时长"
            } else {
                "恢复完整画幅"
            })
            .clicked()
        {
            video_edit::reset(&mut self.draft);
        }
        if ui.button("还原本次修改").clicked() {
            self.draft = self.original.clone();
        }
        if let Some(p) = &self.player
            && !p.error.is_empty()
        {
            ui.colored_label(C::LIGHT_RED, &p.error);
        }
        if !self.error.is_empty() {
            ui.colored_label(C::LIGHT_RED, &self.error);
        }
    }
    fn show(&mut self, ui: &mut Ui) -> Option<bool> {
        self.frames += 1;
        let mut result = None;
        let trim = self.field == "trim";
        self.render(ui);
        ui.horizontal_wrapped(|ui| {
            ui.heading(if trim { "视频剪辑" } else { "画面裁剪" });
            ui.weak(format!(
                "#{}   ·   {}",
                key(&self.original["id"]),
                video_edit::summary(&self.draft, self.field)
            ));
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if ui.button("应用到节点").clicked() {
                    result = Some(true);
                }
                if ui.button("返回画布").clicked() {
                    result = Some(false);
                }
            });
        });
        if ui.input(|i| i.key_pressed(Key::Escape)) && !ui.ctx().egui_wants_keyboard_input() {
            result = Some(false);
        }
        ui.separator();
        if self.source.is_none() {
            ui.colored_label(
                C::LIGHT_YELLOW,
                "没有匹配的原片。可手填参数，或在右侧生成原片预览。",
            );
        }
        let side = (ui.available_width() * 0.26).clamp(232., 334.);
        let h = ui.available_height();
        ui.horizontal_top(|ui| {
            let w = (ui.available_width() - side - 16.).max(36.);
            // 外层横排只负责分栏。左栏内部必须纵排，否则播放条会挤掉右栏并使端点坐标失效。
            ui.allocate_ui_with_layout(vec2(w, h), Layout::top_down(Align::LEFT), |ui| {
                let controls = if trim { 92. } else { 52. };
                ui.allocate_ui(vec2(w, (h - controls).max(36.)), |ui| self.surface(ui));
                if trim {
                    self.timeline(ui);
                }
                if let Some(player) = self.player.as_mut() {
                    ui.allocate_ui(vec2(w, 38.), |ui| player.controls(ui));
                }
            });
            ui.allocate_ui_with_layout(vec2(side, h), Layout::top_down(Align::LEFT), |ui| {
                egui::ScrollArea::vertical().show(ui, |ui| self.settings(ui));
            });
        });
        result
    }
}

impl App {
    /// 只取能够通过执行分支校验的预览，历史和前台运行遵循同一规则。
    /// 保留帧和原件的引用，后台收到同 ID 的新结果也不能替换正在对照的画面。
    pub(super) fn open_video_editor(&mut self, idx: usize) -> Result<()> {
        ensure!(
            !self.busy && self.video_editor.is_none(),
            "请先结束当前操作"
        );
        let g = self.g();
        let n = &g["nodes"][idx];
        let field = video_edit::field(n).context("无法识别视频编辑控件")?;
        ensure!(
            !list(&n["inputs"])
                .iter()
                .any(|p| p["name"] == field && !p["link"].is_null()),
            "该参数由上游提供"
        );
        let id = self.canvas.output_key(n);
        let need = id
            .as_deref()
            .and_then(|id| video_edit::reference::Need::resolve(&self.doc, &self.catalog, id));
        let found = need
            .as_ref()
            .and_then(|need| self.gallery.editor_source(need));
        let (source, texture, origin) = match found {
            Some((o, t, label)) => (Some(o), Some(t), label),
            None => (None, None, String::new()),
        };
        let player = source.as_ref().map(|o| Player::new(o.clone(), 1280));
        self.video_editor = Some(Editor {
            tab: self.tabs.id(),
            scope: self.sub,
            idx,
            field,
            original: n.clone(),
            draft: n.clone(),
            source,
            origin,
            ask: false,
            submit: false,
            waiting: None,
            online: false,
            loading: false,
            notice: String::new(),
            player,
            texture,
            frame: Rect::NOTHING,
            range: Rect::NOTHING,
            hold: None,
            edge: None,
            error: String::new(),
            frames: 0,
            decoded: 0,
            demo: false,
        });
        self.widget = None;
        self.inline = None;
        Ok(())
    }
    fn commit_video(&mut self, e: &Editor) -> Result<()> {
        ensure!(
            self.tabs.id() == e.tab
                && self.sub == e.scope
                && self.g()["nodes"][e.idx] == e.original,
            "原节点已改变，未覆盖新内容"
        );
        if e.draft != e.original {
            self.apply_widgets(e.idx, e.draft.clone(), &[])?;
        }
        Ok(())
    }
    pub(super) fn video_edit_view(&mut self, ui: &mut Ui) -> bool {
        let Some(mut e) = self.video_editor.take() else {
            return false;
        };
        self.gallery.hover_video(ui.ctx(), None);
        if self.working() {
            ui.ctx().request_repaint_after(Duration::from_millis(40));
        }
        e.online = self.reconnect.is_none()
            && crate::valid_server(&self.base)
            && !self.busy
            && self.gallery.video_request.is_none()
            && self.canvas.prefix.is_some();
        if e.waiting.is_some() {
            e.notice = self.status.clone();
        }
        // 点开请求说明后才读取缺少的目录。确认前不提交，取消说明绝不自动运行。
        if e.loading && !self.busy {
            e.loading = false;
            if !self.catalog.is_object() {
                e.ask = false;
                e.error = self.status.clone();
            }
        }
        let action = egui::CentralPanel::default()
            .show(ui, |ui| e.show(ui))
            .inner;
        if action.is_none() && e.ask && !e.loading && !self.catalog.is_object() && e.online {
            self.start(false);
            e.loading = true;
        }
        if action.is_none()
            && std::mem::take(&mut e.submit)
            && let Err(err) = self.request_reference(&mut e)
        {
            e.error = err.to_string();
        }
        match action {
            Some(true) => {
                if let Err(err) = self.commit_video(&e) {
                    e.error = err.to_string();
                    self.video_editor = Some(e);
                }
            }
            Some(false) if e.may_leave() => {}
            _ => self.video_editor = Some(e),
        }
        if self.video_editor.is_none() {
            ui.ctx().request_repaint();
        }
        true
    }

    /// 两种探针均只向带项目标记的服务提交同一个合成示例，不接受任意文件或地址。
    pub(crate) fn video_edit_sample(ctx: &egui::Context, crop: bool) -> Result<Self> {
        let base = "http://127.0.0.1:18189";
        let doc = parse(include_str!("../../examples/video-edit.json"))?;
        let mut a = Self::new(doc.clone(), None, base.into());
        a.catalog = backend::catalog(base)?;
        ensure!(
            a.catalog["TextToList"]["python_module"] == "custom_nodes.better_cui_fixture",
            "仅允许隔离服务"
        );
        let api = prompt::compile(&doc, &a.catalog)?;
        let end = backend::execute(base, &doc, &api, |e| a.event(ctx, e))?;
        a.event(ctx, end);
        for (id, sz, count) in [
            ("13", [768, 512], 4),
            ("14", [768, 512], 2),
            ("15", [384, 256], 2),
        ] {
            let source = a
                .gallery
                .nodes
                .get(id)
                .and_then(|b| b.first())
                .and_then(|f| f.original.as_ref())
                .context("未收到视频预览")?;
            ensure!(
                source.size == sz && source.frame_starts.len() == count,
                "视频尺寸或帧数有误"
            );
        }
        a.inspect_node(if crop { "15" } else { "14" })?;
        a.open_video_editor(if crop { 14 } else { 13 })?;
        a.video_editor.as_mut().unwrap().demo = true;
        Ok(a)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::tests::{gesture, text_control, tick};
    use egui::Context;
    const DEMO: &str = include_str!("../../examples/video-edit.json");

    fn click(ctx: &Context, a: &mut App, name: &str) {
        for _ in 0..3 {
            tick(ctx, a, vec![]);
        }
        let at = text_control(ctx, a, name, 0.);
        gesture(ctx, a, at, at);
    }

    #[test]
    fn video_edit_values_and_fallback() -> Result<()> {
        let mut n = parse(DEMO)?["nodes"][14].clone();
        let sz = vec2(768., 512.);
        let v = &mut n["widgets_values"][0]["crop"];
        v["x"] = json!(97);
        v["y"] = json!(67);
        v["width"] = json!(981);
        v["height"] = json!(65);
        assert_eq!(
            region(v, sz),
            Some(Rect::from_min_size(pos2(96., 66.), vec2(672., 64.)))
        );
        v["height"] = json!(1);
        assert!(region(v, sz).is_none());
        v["height"] = json!(256);
        v["custom"] = json!("keep");
        video_edit::reset(&mut n);
        assert_eq!(n["widgets_values"][0]["crop"]["custom"], "keep");
        assert!(region(&n["widgets_values"][0]["crop"], sz).is_none());
        assert_eq!(
            super::super::partial::preview_chain("VIDEO", &V::Null)[0].0,
            "PreviewAny"
        );
        // 不接受同名但默认截取一段或缺少输出声明的插件。
        let mut cat = json!({"VideoTrim":{"input":{"required":{"video":["VIDEO"],"trim":["VIDEO_EDIT",{"socketless":true,"default":{"trim":{"start_time":0,"duration":0}}}],"strict_duration":["BOOLEAN",{"default":false}]}},"output_node":true}});
        assert!(video_edit::preview(&cat));
        let node = prompt::create("VideoTrim", &cat["VideoTrim"], [0., 0.]);
        assert_eq!(
            node["widgets_values"],
            json!([{"trim":{"start_time":0,"duration":0}},false])
        );
        assert_eq!(
            prompt::names(&node, &cat["VideoTrim"]),
            ["trim", "strict_duration"]
        );
        assert!(!list(&node["inputs"]).iter().any(|p| p["name"] == "trim"));
        cat["VideoTrim"]["input"]["required"]["trim"][1]["default"]["trim"]["duration"] = json!(1);
        assert!(!video_edit::preview(&cat));
        Ok(())
    }

    #[test]
    fn video_edit_offline_commit_and_conflict() -> Result<()> {
        let ctx = Context::default();
        let doc = parse(DEMO)?;
        let mut a = App::new(doc.clone(), None, String::new());
        a.action(Action::Widget(14, 0, Pos2::ZERO))?;
        click(&ctx, &mut a, "恢复完整画幅");
        assert_eq!(a.doc, doc);
        click(&ctx, &mut a, "还原本次修改");
        click(&ctx, &mut a, "返回画布");
        assert!(a.video_editor.is_none() && a.undo.is_empty());
        a.open_video_editor(13)?;
        click(&ctx, &mut a, "恢复完整时长");
        click(&ctx, &mut a, "应用到节点");
        assert_eq!(
            a.doc["nodes"][13]["widgets_values_named"]["trim"]["trim"]["start_time"],
            0
        );
        assert_eq!(a.undo.len(), 1);
        a.history(false);
        assert!(a.doc == doc);
        a.open_video_editor(13)?;
        click(&ctx, &mut a, "严格时长");
        a.doc["nodes"][13]["title"] = json!("new title");
        click(&ctx, &mut a, "应用到节点");
        assert!(a.video_editor.as_ref().is_some_and(|e| !e.error.is_empty()));
        assert_eq!(a.doc["nodes"][13]["widgets_values"][1], false);
        Ok(())
    }

    #[test]
    #[ignore = "只向标记过的隔离服务提交无模型内置视频"]
    fn video_edit_queue() -> Result<()> {
        let base = "http://127.0.0.1:18189";
        ensure!(
            std::env::var("BETTER_CUI_TEST_SERVER")? == base,
            "仅允许隔离后端"
        );
        let ctx = Context::default();
        let mut a = App::video_edit_sample(&ctx, true)?;
        let doc = a.doc.clone();
        for _ in 0..4 {
            tick(&ctx, &mut a, vec![]);
        }
        let frame = a.video_editor.as_ref().unwrap().frame;
        let at = |x: f32, y: f32| frame.min + frame.size() * vec2(x / 768., y / 512.);
        gesture(&ctx, &mut a, at(192., 128.), at(256., 160.));
        assert_eq!(
            a.video_editor.as_ref().unwrap().draft["widgets_values"][0]["crop"]["x"],
            160
        );
        gesture(&ctx, &mut a, at(544., 352.), at(608., 384.));
        assert!(a.doc == doc);
        click(&ctx, &mut a, "应用到节点");
        let crop = &a.doc["nodes"][14]["widgets_values"][0];
        assert_eq!(
            crop["crop"],
            json!({"x":160,"y":96,"width":448,"height":288})
        );
        assert_eq!(a.doc["nodes"][14]["widgets_values_named"]["crop"], *crop);
        a.open_video_editor(13)?;
        for _ in 0..4 {
            tick(&ctx, &mut a, vec![]);
        }
        let bar = a.video_editor.as_ref().unwrap().range;
        assert!(bar.width() > 640. && bar.right() < 1200. && bar.bottom() <= 900.);
        let x = |v| bar.left_center() + vec2(bar.width() * v, 0.);
        let o = a.video_editor.as_ref().unwrap().source.as_ref().unwrap();
        println!(
            "video_range original={:?} seconds={} bar={bar:?}",
            o.frame_starts,
            o.media.unwrap().seconds
        );
        gesture(&ctx, &mut a, x(0.25), x(0.02));
        let e = a.video_editor.as_ref().unwrap();
        println!(
            "video_range first={} edge={:?} bar={:?}",
            e.draft["widgets_values"][0], e.edge, e.range
        );
        assert_eq!(
            e.draft["widgets_values"][0]["trim"]["start_time"].as_f64(),
            Some(0.)
        );
        gesture(&ctx, &mut a, x(0.75), x(0.5));
        let e = a.video_editor.as_ref().unwrap();
        println!(
            "video_range second={} edge={:?} bar={:?}",
            e.draft["widgets_values"][0], e.edge, e.range
        );
        assert_eq!(
            e.draft["widgets_values"][0]["trim"]["duration"].as_f64(),
            Some(1.)
        );
        click(&ctx, &mut a, "应用到节点");
        let trim = &a.doc["nodes"][13]["widgets_values"][0];
        assert_eq!(trim["trim"]["start_time"].as_f64(), Some(0.));
        assert_eq!(trim["trim"]["duration"].as_f64(), Some(1.));
        assert_eq!(a.doc["nodes"][13]["widgets_values_named"]["trim"], *trim);
        a.start(true);
        let mut ids = vec![];
        while a.working() {
            let e = a.rx.recv_timeout(Duration::from_secs(30))?;
            if let Event::Run(_, ref ev) = e
                && let Event::Queued(id) = ev.as_ref()
            {
                ids.push(id.clone());
            }
            a.event(&ctx, e);
        }
        assert_eq!(ids.len(), 1);
        let h = backend::get(&backend::http(), &format!("{base}/history/{}", ids[0]))?;
        let entry = &h[&ids[0]];
        assert!(entry["prompt"][3]["extra_pnginfo"]["workflow"] == a.doc);
        assert_eq!(entry["outputs"]["15"]["images"][0]["type"], "temp");
        let file = a.gallery.nodes["15"][0].original.as_ref().unwrap();
        assert_eq!(file.size, [448, 288]);
        assert_eq!(file.frame_starts.len(), 2);
        let path = file.path.to_path_buf();
        assert!(path.is_file());
        println!(
            "video_edit pointer=move,resize,start,end crop=448x288 frames=2 named=match history=match"
        );
        a.history(false);
        a.history(false);
        assert!(a.doc == doc);
        a.gallery.clear_media();
        assert!(!path.exists());
        // 删除合成示例全部预览，再从 VIDEO 插口连接新的原生输出。
        let mut clean = doc;
        clean["nodes"].as_array_mut().unwrap().truncate(12);
        clean["links"].as_array_mut().unwrap().truncate(14);
        clean["nodes"][5]["outputs"][0]["links"] = json!([]);
        let mut b = App::new(clean.clone(), None, base.into());
        b.catalog = a.catalog;
        b.canvas.selected = vec![5];
        b.preview_ports();
        click(&ctx, &mut b, "接上并运行");
        ensure!(b.working(), "未提交 VIDEO 预览");
        while b.working() {
            let e = b.rx.recv_timeout(Duration::from_secs(30))?;
            b.event(&ctx, e);
        }
        let preview = &b.doc["nodes"][12];
        assert_eq!(preview["type"], "VideoTrim");
        let id = key(&preview["id"]);
        let file = b.gallery.nodes[&id][0].original.as_ref().unwrap();
        assert_eq!(file.size, [768, 512]);
        assert_eq!(file.frame_starts.len(), 4);
        b.history(false);
        assert!(b.doc == clean);
        println!(
            "video_edit port=VIDEO preview=VideoTrim full=768x512 frames=4 undo=match clear_media=released"
        );
        Ok(())
    }

    /// 执行图比画布编号更可靠。直通预览可以来自同一端口的另一条边，却不能来自同
    /// 一个插件的第二路视频，也不能用隔壁实例或已裁过的旧结果代替完整输入。
    #[test]
    fn video_edit_reference_keys() {
        use crate::video_edit::reference::{Need, Tags};
        let mut api = json!({
            "1:3":{"class_type":"Pair","inputs":{"file":"a.mp4","config":{"depth":2}}},
            "2:3":{"class_type":"Pair","inputs":{"file":"a.mp4","config":{"depth":2}}},
            "4":{"class_type":"VideoTrim","inputs":{"video":["1:3",1],"trim":{"trim":{"start_time":0,"duration":0}}}},
            "5":{"class_type":"VideoCrop","inputs":{"video":["1:3",1],"crop":{"crop":{"x":0,"y":0,"width":20,"height":20}}}}
        });
        let history = json!({"outputs":{"4":{"images":[{"filename":"a.mp4"}]},"5":{"images":[{"filename":"b.mp4"}]}}});
        let mut tags = Tags::read(&api, &history);
        let complete = tags.take("4").unwrap();
        let crop = tags.take("5").unwrap();
        let cat = json!({"Pair":{"output":["VIDEO","VIDEO"]}});
        let ask = |graph: &V| Need::from_api(graph, &cat, "5").unwrap();
        assert!(ask(&api).full(complete) && !ask(&api).single);
        assert!(!ask(&api).full(crop));
        // 历史对 FLOAT 的归一化不应导致漏匹配，大整数种子仍需逐位区分。
        let key = |v: V| {
            let mut g = api.clone();
            g["1:3"]["inputs"]["number"] = v;
            ask(&g).key
        };
        assert_eq!(key(json!(2)), key(json!(2.0)));
        assert_ne!(key(json!(2)), key(json!(2.5)));
        assert_ne!(key(json!(1u64 << 60)), key(json!((1u64 << 60) + 1)));
        api["1:3"]["_meta"] = json!({"title":"rename"});
        assert!(ask(&api).full(complete));
        for edge in [json!(["1:3", 0]), json!(["2:3", 1])] {
            let mut graph = api.clone();
            graph["5"]["inputs"]["video"] = edge;
            assert!(!ask(&graph).full(complete));
        }
        api["1:3"]["inputs"]["file"] = json!("b.mp4");
        assert!(!ask(&api).full(complete));
        api["1:3"]["inputs"]["cycle"] = json!(["4", 0]);
        assert!(Need::from_api(&api, &cat, "5").is_none());
    }

    fn collect(a: &mut App, ctx: &Context) -> Result<Vec<String>> {
        let mut queued = vec![];
        while a.working() {
            let event = a.rx.recv_timeout(Duration::from_secs(30))?;
            if let Event::Run(_, ref e) = event {
                match &**e {
                    Event::Queued(id) => queued.push(id.clone()),
                    Event::Error(msg) => anyhow::bail!("{msg}"),
                    _ => {}
                }
            }
            a.event(ctx, event);
        }
        Ok(queued)
    }
    #[test]
    #[ignore = "只提交隔离服务内置的合成视频，检查剪辑历史和独立原片请求"]
    fn video_edit_reference_queue() -> Result<()> {
        let base = "http://127.0.0.1:18189";
        ensure!(
            std::env::var("BETTER_CUI_TEST_SERVER")? == base,
            "仅允许隔离服务"
        );
        let ctx = Context::default();
        let mut a = App::video_edit_sample(&ctx, false)?;
        a.video_editor = None;
        // 控件已改，但之前执行的直通输出仍可作为同一输入的参考。
        let part = a.doc["nodes"][13]["widgets_values"].clone();
        a.doc["nodes"][12]["widgets_values"] = part;
        prompt::sync_named(&mut a.doc["nodes"][12], &a.catalog["VideoTrim"]);
        a.open_video_editor(12)?;
        assert_eq!(
            a.video_editor
                .take()
                .unwrap()
                .source
                .unwrap()
                .frame_starts
                .len(),
            4
        );
        // 重新执行后只有短片。即使手动归零，也绝不能把这两帧当成完整视频。
        a.gallery.clear_media();
        a.canvas.selected = vec![12];
        a.action(Action::RunSelected)?;
        let ids = collect(&mut a, &ctx)?;
        assert_eq!(ids.len(), 1);
        let short = a.gallery.nodes["13"][0].original.clone().unwrap();
        assert_eq!(short.frame_starts.len(), 2);
        let trimmed = a.doc.clone();
        video_edit::reset(&mut a.doc["nodes"][12]);
        a.open_video_editor(12)?;
        assert!(a.video_editor.take().unwrap().source.is_none());
        a.doc = trimmed;
        // 使分支确实含有运行后自动递增的值，而非仅验证无种子的工作流。
        let mut counter = prompt::create("PrimitiveInt", &a.catalog["PrimitiveInt"], [-310., 50.]);
        counter["widgets_values"] = json!([1645127, "increment"]);
        let counter = insert(&mut a.doc, counter)?;
        let color = list(&a.doc["nodes"][0]["inputs"])
            .iter()
            .position(|p| p["name"] == "color")
            .unwrap();
        connect(&mut a.doc, (counter, 0), (0, color))?;
        let doc = a.doc.clone();
        let mut advance = doc.clone();
        assert!(prompt::next_seeds(&mut advance, &a.catalog));
        assert_ne!(
            advance["nodes"][counter]["widgets_values"][0],
            doc["nodes"][counter]["widgets_values"][0]
        );
        let serial = a.serial;
        a.repeats = 3;
        a.open_video_editor(12)?;
        click(&ctx, &mut a, "生成原片预览…");
        click(&ctx, &mut a, "取消请求");
        assert!(!a.working() && a.serial == serial);
        click(&ctx, &mut a, "严格时长");
        click(&ctx, &mut a, "生成原片预览…");
        click(&ctx, &mut a, "确认运行一次");
        let got = collect(&mut a, &ctx)?;
        assert_eq!(got.len(), 1);
        assert!(a.gallery.video_request.is_none() && a.submitting.is_none());
        let e = a.video_editor.take().unwrap();
        ensure!(e.source.is_some(), "{} {}", e.error, a.status);
        assert_eq!(e.source.as_ref().unwrap().frame_starts.len(), 4);
        assert_eq!(e.draft["widgets_values"][1], true);
        assert!(a.doc == doc && a.undo.is_empty() && a.repeats == 3);
        assert!(Arc::ptr_eq(
            &short,
            a.gallery.nodes["13"][0].original.as_ref().unwrap()
        ));
        let file = e.source.as_ref().unwrap().path.to_path_buf();
        drop(e);
        let h = backend::get(&backend::http(), &format!("{base}/history/{}", got[0]))?;
        let entry = &h[&got[0]];
        assert_eq!(entry["prompt"][4], json!(["13"]));
        assert!(entry["prompt"][2].get("14").is_none() && entry["prompt"][2].get("15").is_none());
        let snapshot = &entry["prompt"][3]["extra_pnginfo"]["workflow"];
        assert!(video_edit::full(&snapshot["nodes"][12]));
        assert_eq!(
            snapshot["nodes"][12]["widgets_values_named"]["trim"]["trim"]["duration"],
            0
        );
        assert_eq!(snapshot["nodes"][12]["widgets_values"][1], false);
        println!(
            "video_reference full=4 trimmed=2 after_reset=none cancelled=0 submitted=1 repeats=3 seeds=unchanged draft=kept output=preserved"
        );
        // 修改位置不影响缓存；改深层上游则失效。还原后可以继续用同一个文件。
        a.doc["nodes"][0]["pos"] = json!([14, 29]);
        a.open_video_editor(12)?;
        assert_eq!(
            a.video_editor
                .take()
                .unwrap()
                .source
                .unwrap()
                .path
                .to_path_buf(),
            file
        );
        a.doc["nodes"][counter]["widgets_values"][0] = json!(1645128);
        a.open_video_editor(12)?;
        assert!(a.video_editor.take().unwrap().source.is_none());
        a.doc = doc.clone();
        // 第二次排队刚确认后切到同编号工作流，回包只能落在原标签。
        a.open_video_editor(12)?;
        let mut editor = a.video_editor.take().unwrap();
        a.request_reference(&mut editor)?;
        drop(editor);
        while a.busy {
            let ev = a.rx.recv_timeout(Duration::from_secs(30))?;
            a.event(&ctx, ev);
        }
        assert!(a.working());
        a.add_document(doc, None);
        collect(&mut a, &ctx)?;
        assert!(a.gallery.video_reference.is_none() && a.gallery.nodes.is_empty());
        a.activate(0)?;
        assert!(a.gallery.video_reference.is_some() && a.gallery.video_request.is_none());
        assert!(!file.exists());
        let last = a
            .gallery
            .video_reference
            .as_ref()
            .unwrap()
            .1
            .path
            .to_path_buf();
        a.clear_previews()?;
        assert!(!last.exists());
        // 裁剪的完整输入仍需保留上游的时间截取。即使两者均为输出节点，
        // 也只有裁剪节点的全幅视频应进入临时缓存。
        a.open_video_editor(14)?;
        click(&ctx, &mut a, "生成原片预览…");
        click(&ctx, &mut a, "确认运行一次");
        assert_eq!(collect(&mut a, &ctx)?.len(), 1);
        let e = a.video_editor.take().unwrap();
        let crop = e.source.as_ref().context("裁剪页没有拿到原片")?;
        assert_eq!(crop.size, [768, 512]);
        assert_eq!(crop.frame_starts.len(), 2);
        assert!(a.gallery.nodes.is_empty());
        drop(e);
        a.gallery.begin_branch(&["other".to_owned()].into());
        assert!(a.gallery.video_reference.is_some());
        a.gallery.begin_branch(&["14".to_owned()].into());
        assert!(a.gallery.video_reference.is_none());
        println!("video_reference crop=768x512 upstream_trim=2 branch=isolated");
        for (id, frames) in [(&ids[0], 0), (&got[0], 4)] {
            let prev = a.serial;
            a.busy = true;
            a.event(&ctx, jobs::history(base, id)?);
            assert!(collect(&mut a, &ctx)?.is_empty());
            a.open_video_editor(12)?;
            let e = a.video_editor.take().unwrap();
            assert_eq!(e.source.map_or(0, |s| s.frame_starts.len()), frames);
            assert_eq!(a.serial, prev);
        }
        println!(
            "video_reference moved=reused upstream=invalidated tab=isolated history=trimmed,full resubmitted=0 clear_media=released"
        );
        Ok(())
    }
}

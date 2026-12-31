//! 边界框放大编辑页。文档在确认前保持不变，编辑器仅维护当前节点的草稿。
//! 后台仍可接收任务结果，确认时复核标签、子图和原节点，避免覆盖并发修改。
use super::*;
use crate::boxes::{self, Hold};
use egui::{Rect, Sense, Vec2};

pub(super) struct Editor {
    tab: u64,
    scope: Option<usize>,
    pub(super) idx: usize,
    pub(super) original: V,
    pub(super) source_demo: bool,
    background: Option<egui::TextureId>,
    draft: V,
    size: Vec2,
    selected: Option<usize>,
    grid: bool,
    hold: Option<Hold>,
    frame: Rect,
    error: String,
    confirm: bool,
    pub frames: usize,
    probe: Option<f32>,
    // 只存边界框数组，不复制画布、预览或目录。文本框的连续输入由 egui 自己撤销。
    undo: Vec<(V, Option<usize>)>,
    redo: Vec<(V, Option<usize>)>,
}

enum Finish {
    Apply,
    Cancel,
}

impl Editor {
    pub fn animate(&mut self, s: f32) {
        self.probe = Some(s);
    }
    fn items(&self) -> &[V] {
        list(&self.draft["widgets_values"][2])
    }
    fn dirty(&self) -> bool {
        self.draft != self.original
    }
    pub fn may_leave(&self) -> bool {
        !self.dirty()
            || rfd::MessageDialog::new()
                .set_title("边界框编辑")
                .set_description("放弃未应用的布局修改？")
                .set_buttons(rfd::MessageButtons::YesNo)
                .show()
                == rfd::MessageDialogResult::Yes
    }
    fn remember(&mut self, old: V, selected: Option<usize>) {
        if old == self.draft["widgets_values"][2] {
            return;
        }
        if self.undo.len() >= 32 {
            self.undo.remove(0);
        }
        self.undo.push((old, selected));
        self.redo.clear();
    }
    fn history(&mut self, redo: bool) {
        let (src, dst) = if redo {
            (&mut self.redo, &mut self.undo)
        } else {
            (&mut self.undo, &mut self.redo)
        };
        if let Some((items, selected)) = src.pop() {
            let prior = std::mem::replace(&mut self.draft["widgets_values"][2], items);
            dst.push((prior, self.selected));
            self.selected = selected;
            self.hold = None;
        }
    }
    fn remove(&mut self, i: usize) {
        let old = self.draft["widgets_values"][2].clone();
        self.draft["widgets_values"][2]
            .as_array_mut()
            .unwrap()
            .remove(i);
        self.remember(old, self.selected);
        self.selected = (!self.items().is_empty()).then_some(i.saturating_sub(1));
    }

    /// 操作使用像素值，调整左上角时保持大小。已有外部框只在明确修改时才裁到画幅内。
    fn properties(&mut self, ui: &mut Ui, i: usize) {
        let mut b = self.items()[i].clone();
        let size = self.size;
        let count = self.items().len();
        ui.horizontal(|ui| {
            ui.colored_label(
                boxes::tint(i),
                RichText::new(format!("区域 {:02}", i + 1)).strong(),
            );
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if ui.button("删除").clicked() {
                    self.remove(i);
                }
            });
        });
        if self.items().len() != count {
            return;
        }
        let r = boxes::bounds(&b).unwrap();
        let mut w = r.width().min(size.x) as i32;
        let mut h = r.height().min(size.y) as i32;
        let mut x = r.left() as i32;
        let mut y = r.top() as i32;
        let mut moved = false;
        egui::Grid::new("box-coordinates")
            .num_columns(4)
            .spacing([8., 8.])
            .show(ui, |ui| {
                for (label, num, max, end) in [
                    ("X", &mut x, (size.x - r.width()).max(0.) as i32, false),
                    ("Y", &mut y, (size.y - r.height()).max(0.) as i32, true),
                    (
                        "宽",
                        &mut w,
                        (size.x - r.left().max(0.)).max(1.) as i32,
                        false,
                    ),
                    (
                        "高",
                        &mut h,
                        (size.y - r.top().max(0.)).max(1.) as i32,
                        true,
                    ),
                ] {
                    let min = i32::from(label == "宽" || label == "高");
                    ui.label(label);
                    moved |= ui.add(egui::DragValue::new(num).range(min..=max)).changed();
                    if end {
                        ui.end_row();
                    }
                }
            });
        if moved {
            let extent = vec2(w as f32, h as f32).clamp(Vec2::splat(1.), size);
            let near = vec2(x as f32, y as f32)
                .clamp(Vec2::ZERO, size - extent)
                .to_pos2();
            boxes::set_bounds(&mut b, Rect::from_min_size(near, extent));
        }
        ui.separator();
        ui.horizontal(|ui| {
            for (kind, label) in [("obj", "物体区域"), ("text", "文字区域")] {
                if ui
                    .selectable_label((b["metadata"]["type"] == "text") == (kind == "text"), label)
                    .clicked()
                {
                    b["metadata"]["type"] = json!(kind);
                }
            }
        });
        for (key, label) in [("text", "画面文字"), ("desc", "区域描述")] {
            if key == "text" && b["metadata"]["type"] != "text" {
                continue;
            }
            ui.label(label);
            let mut value = text(&b["metadata"][key]).to_string();
            if ui
                .add(
                    egui::TextEdit::multiline(&mut value)
                        .id_salt(key)
                        .desired_rows(if key == "text" { 2 } else { 4 })
                        .desired_width(f32::INFINITY),
                )
                .changed()
            {
                b["metadata"][key] = V::String(value);
            }
        }
        ui.label("配色");
        let mut colors = list(&b["metadata"]["palette"]).to_vec();
        let mut remove = None;
        ui.horizontal_wrapped(|ui| {
            for (j, color) in colors.iter_mut().take(5).enumerate() {
                let c = C::from_hex(text(color)).unwrap_or(C::GRAY);
                let mut rgb = [c.r(), c.g(), c.b()];
                let res = ui
                    .color_edit_button_srgb(&mut rgb)
                    .on_hover_text("点击更改颜色，右键移除");
                if res.changed() {
                    *color = json!(format!("#{:02x}{:02x}{:02x}", rgb[0], rgb[1], rgb[2]));
                }
                if res.secondary_clicked() {
                    remove = Some(j);
                }
            }
            if colors.len() < 5 && ui.button("+ 颜色").clicked() {
                colors.push(json!("#72bdff"));
            }
        });
        if let Some(j) = remove {
            colors.remove(j);
        }
        if colors != list(&b["metadata"]["palette"]) {
            b["metadata"]["palette"] = V::Array(colors);
        }
        if self.items()[i] != b {
            let old = self.draft["widgets_values"][2].clone();
            self.draft["widgets_values"][2][i] = b;
            self.remember(old, Some(i));
        }
    }

    fn sidebar(&mut self, ui: &mut Ui) {
        ui.spacing_mut().item_spacing = vec2(8., 8.);
        ui.heading(format!("布局顺序 · {}", self.items().len()));
        let count = self.items().len();
        egui::ScrollArea::vertical()
            .id_salt("box-list")
            .max_height(168.)
            .show_rows(ui, 25., count, |ui, range| {
                for i in range {
                    let m = &self.items()[i]["metadata"];
                    let (t, s) = if m["type"] == "text" {
                        ("文字", text(&m["text"]))
                    } else {
                        ("物体", text(&m["desc"]))
                    };
                    let label = format!(
                        "{:02}   {}   {}",
                        i + 1,
                        t,
                        s.chars().take(42).collect::<String>()
                    );
                    if ui
                        .add_sized(
                            [ui.available_width(), 25.],
                            Button::selectable(
                                self.selected == Some(i),
                                RichText::new(label).color(boxes::tint(i)),
                            )
                            .truncate(),
                        )
                        .clicked()
                    {
                        self.selected = Some(i);
                    }
                }
            });
        let Some(i) = self.selected else {
            ui.weak("拖出一个矩形，或点击已有区域。");
            return;
        };
        ui.horizontal(|ui| {
            for (to, label) in [
                (i.saturating_sub(1), "上移"),
                ((i + 1).min(count - 1), "下移"),
            ] {
                if ui.add_enabled(to != i, Button::new(label)).clicked() {
                    let old = self.draft["widgets_values"][2].clone();
                    self.draft["widgets_values"][2]
                        .as_array_mut()
                        .unwrap()
                        .swap(i, to);
                    self.remember(old, Some(i));
                    self.selected = Some(to);
                }
            }
        });
        ui.separator();
        let selected = self.selected.unwrap();
        ui.push_id(selected, |ui| self.properties(ui, selected));
    }

    fn surface(&mut self, ui: &mut Ui) {
        let available = ui.available_size().max(Vec2::splat(1.));
        let (area, _) = ui.allocate_exact_size(available, Sense::hover());
        ui.painter().rect_filled(area, 7., C::from_rgb(11, 14, 20));
        let frame = boxes::fit(
            area.shrink(16f32.min(area.size().min_elem() * 0.2)),
            self.size,
        );
        if frame != self.frame {
            self.hold = None;
            self.frame = frame;
        }
        let res = ui.interact(frame, ui.scope_id().with("layout"), Sense::click_and_drag());
        let (pointer, origin, mods, focused, escape) = ui.input(|i| {
            (
                i.pointer.interact_pos(),
                i.pointer.press_origin(),
                i.modifiers,
                i.focused,
                i.key_pressed(Key::Escape),
            )
        });
        if res.hovered() {
            ui.ctx().set_cursor_icon(egui::CursorIcon::Crosshair);
        }
        if (res.drag_started_by(egui::PointerButton::Primary) || res.clicked())
            && let Some(start) = origin.or(pointer)
        {
            self.hold = Hold::begin(self.idx, &self.draft, frame, start, self.selected, mods.alt);
            self.selected = self.hold.and_then(|h| h.target);
            if res.clicked() {
                self.hold = None
            }
        }
        if !focused || escape {
            self.hold = None
        }
        let snap = self.grid && !mods.shift;
        let mut draft = None;
        if let Some(h) = self.hold
            && let Some(p) = pointer
        {
            if res.drag_stopped() {
                let old = self.draft["widgets_values"][2].clone();
                match h.finish(&mut self.draft, p, snap) {
                    Ok(next) => {
                        self.remember(old, self.selected);
                        self.selected = next;
                    }
                    Err(e) => self.error = e.to_string(),
                }
                self.hold = None;
                ui.ctx().request_repaint();
            } else {
                draft = Some((h.target, h.preview(p, snap)));
            }
        } else if res.drag_stopped() {
            self.hold = None
        }
        // 隐藏窗口压测只叠加临时拖动轮廓，不把动画写到工作流或草稿。
        if let Some(t) = self.probe {
            let at = vec2(0.14 + 0.09 * (t * 4.).sin(), 0.1 + 0.06 * (t * 3.).cos()) * self.size;
            draft = Some((None, Rect::from_min_size(at.to_pos2(), self.size * 0.26)));
        }
        boxes::paint(
            ui.painter(),
            &self.draft,
            frame,
            self.selected,
            draft,
            self.grid,
            self.background,
        );
    }

    fn show(&mut self, ui: &mut Ui) -> Option<Finish> {
        self.frames += 1;
        let mut result = None;
        let editing = ui.ctx().egui_wants_keyboard_input() || egui::Popup::is_any_open(ui.ctx());
        let esc = ui.input(|i| i.key_pressed(Key::Escape)) && !editing && self.hold.is_none();
        if !editing && self.hold.is_none() && !self.confirm {
            if let Some(i) = self.selected
                && ui.input(|s| s.key_pressed(Key::Delete) || s.key_pressed(Key::Backspace))
            {
                self.remove(i);
            }
            if ui.input(|s| s.modifiers.command && (s.key_pressed(Key::Z) || s.key_pressed(Key::Y)))
            {
                self.history(ui.input(|s| s.modifiers.shift || s.key_pressed(Key::Y)));
            }
        }
        egui::CentralPanel::default().show(ui, |ui| {
            self.controls(ui, esc, &mut result);
        });
        result
    }

    fn controls(&mut self, ui: &mut Ui, esc: bool, decision: &mut Option<Finish>) {
        let mut result = None;
        ui.spacing_mut().item_spacing = vec2(10., 9.);
        ui.horizontal_wrapped(|ui| {
            ui.heading("边界框");
            ui.weak(format!(
                "{} × {} px    ·    #{}",
                self.size.x,
                self.size.y,
                key(&self.original["id"])
            ));
            ui.separator();
            ui.checkbox(&mut self.grid, "网格吸附");
            if ui
                .add_enabled(!self.undo.is_empty(), Button::new("撤销"))
                .clicked()
            {
                self.history(false);
            }
            if ui
                .add_enabled(!self.redo.is_empty(), Button::new("重做"))
                .clicked()
            {
                self.history(true);
            }
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if ui
                    .add(
                        Button::new("应用到节点")
                            .min_size(vec2(112., 32.))
                            .fill(C::from_rgb(42, 101, 193)),
                    )
                    .clicked()
                {
                    result = Some(Finish::Apply);
                }
                if ui.button("返回画布").clicked() || esc {
                    if self.dirty() {
                        self.confirm = true;
                    } else {
                        result = Some(Finish::Cancel);
                    }
                }
            });
        });
        ui.separator();
        if self.confirm {
            ui.horizontal_wrapped(|ui| {
                ui.colored_label(C::LIGHT_YELLOW, "放弃未应用的修改？");
                if ui.button("继续编辑").clicked() {
                    self.confirm = false;
                }
                if ui.button("放弃并返回").clicked() {
                    result = Some(Finish::Cancel);
                }
            });
        }
        if !self.error.is_empty() {
            ui.colored_label(C::LIGHT_RED, &self.error);
        }
        let incoming = list(&self.original["inputs"])
            .iter()
            .any(|p| !p["link"].is_null() && matches!(text(&p["name"]), "background" | "bboxes"));
        if incoming {
            ui.colored_label(
                C::LIGHT_YELLOW,
                if self.background.is_some() {
                    "已加载上游背景。上游框不变时保留手动调整，收到新框时更新布局。"
                } else {
                    "运行后同步已连接的背景和边界框。上游框不变时保留手动调整。"
                },
            );
        }
        ui.weak("空白处拖动画框   ·   拖动边角缩放   ·   Alt 点击切换重叠区域   ·   按住 Shift 暂停吸附");
        let width = (ui.available_width() * 0.27).clamp(245., 355.);
        ui.horizontal_top(|ui| {
            let height = ui.available_height();
            let left = (ui.available_width() - width - 12.).max(36.);
            ui.allocate_ui(vec2(left, height), |ui| self.surface(ui));
            ui.allocate_ui_with_layout(vec2(width, height), Layout::top_down(Align::LEFT), |ui| {
                egui::ScrollArea::vertical()
                    .id_salt("box-settings")
                    .show(ui, |ui| {
                        ui.push_id(("box", self.tab, self.idx), |ui| self.sidebar(ui));
                    });
            });
        });
        *decision = result;
    }

    fn apply(&self, a: &mut App) -> Result<()> {
        ensure!(
            a.tabs.id() == self.tab
                && a.sub == self.scope
                && a.g()["nodes"][self.idx] == self.original,
            "原节点已变化，未覆盖原布局"
        );
        if self.dirty() {
            boxes::check(&self.draft)?;
            a.apply_widgets(self.idx, self.draft.clone(), &[])?;
        }
        Ok(())
    }
}

impl App {
    /// 固定服务与内置无模型样例，不接受文件覆盖。进入编辑器前完成整轮提交和回读。
    pub(crate) fn box_source_sample(ctx: &egui::Context) -> Result<Self> {
        let base = "http://127.0.0.1:18189";
        let mut a = Self::new(
            parse(include_str!("../../examples/boxes-input.json"))?,
            None,
            base.into(),
        );
        a.catalog = backend::catalog(base)?;
        ensure!(
            a.catalog["TextToList"]["python_module"] == "custom_nodes.better_cui_fixture",
            "仅允许隔离测试服务"
        );
        let api = prompt::compile(&a.doc, &a.catalog)?;
        let submitted = a.doc.clone();
        let end = backend::execute(base, &submitted, &api, |e| a.event(ctx, e))?;
        a.event(ctx, end);
        let n = &a.doc["nodes"][5];
        ensure!(
            a.gallery.box_sources.texture(Some("6"), n).is_some()
                && n["widgets_values"][2][0]["x"] == 64
                && list(&n["widgets_values"][2]).len() == 3,
            "背景或输入框缺失"
        );
        a.inspect_node("6")?;
        a.open_selected_boxes()?;
        a.boxes.as_mut().unwrap().source_demo = true;
        Ok(a)
    }
    pub(crate) fn open_selected_boxes(&mut self) -> Result<()> {
        let i = *self.canvas.selected.last().context("请先选择边界框节点")?;
        self.open_boxes(i, None)
    }
    pub(super) fn open_boxes(&mut self, i: usize, selected: Option<usize>) -> Result<()> {
        ensure!(!self.busy && self.boxes.is_none(), "请先结束当前操作");
        let n = &self.g()["nodes"][i];
        let size = boxes::check(n)?;
        let count = list(&n["widgets_values"][2]).len();
        let selected = selected
            .filter(|j| *j < count)
            .or((count != 0).then_some(0));
        self.boxes = Some(Editor {
            tab: self.tabs.id(),
            scope: self.sub,
            idx: i,
            original: n.clone(),
            source_demo: false,
            background: None,
            draft: n.clone(),
            size,
            selected,
            grid: true,
            hold: None,
            frame: Rect::NOTHING,
            error: String::new(),
            confirm: false,
            frames: 0,
            probe: None,
            undo: vec![],
            redo: vec![],
        });
        self.widget = None;
        self.inline = None;
        Ok(())
    }

    pub(super) fn box_view(&mut self, ui: &mut Ui) -> bool {
        let Some(mut editor) = self.boxes.take() else {
            return false;
        };
        self.gallery.hover_video(ui.ctx(), None);
        if self.working() {
            ui.ctx().request_repaint_after(Duration::from_millis(40));
        }
        editor.background = self.gallery.box_sources.texture(
            self.canvas.output_key(&editor.original).as_deref(),
            &editor.original,
        );
        match editor.show(ui) {
            Some(Finish::Cancel) => {}
            Some(Finish::Apply) => {
                if let Err(e) = editor.apply(self) {
                    editor.error = e.to_string();
                    self.boxes = Some(editor);
                }
            }
            None => self.boxes = Some(editor),
        }
        if self.boxes.is_none() {
            ui.ctx().request_repaint();
        }
        true
    }
}

#[cfg(test)]
mod tests;

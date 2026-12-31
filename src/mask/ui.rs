//! 独占窗口的遮罩编辑器。交互使用图像像素坐标，缩放、平移与系统 DPI
//! 不影响笔刷大小。离开编辑器前由 App 决定是否上传和更新节点。
use super::*;
use crate::{blit::Blit, graph::key};
use egui::{Button, Event, Key, Panel, PointerButton as Btn, Rect, RichText, Ui, Vec2, vec2};

pub enum Action {
    Back,
    Apply,
    Export,
}
#[derive(Clone, Copy, PartialEq, Eq)]
enum Tool {
    Brush,
    Eraser,
    Bucket,
    Wand,
}
enum Gesture {
    Pan(Pos2),
    Stroke(Btn, Pos2, Brush),
}
pub struct Editor {
    surface: Surface,
    pub node: V,
    pub sub: Option<String>,
    pub notice: String,
    brush: Brush,
    tool: Tool,
    painting: bool,
    ink: [u8; 3],
    // 三张缩略图使用同一 CPU 纹理。仅当像素改变时更新。
    thumbs: Option<(u64, egui::TextureHandle)>,
    paint_segments: usize,
    fill: Fill,
    zoom: f32,
    pan: Vec2,
    gesture: Option<Gesture>,
    pressure: bool,
    // winit 将笔和触屏都报告为 Touch，标识必须同时包含设备和接触点。
    contact: Option<(egui::TouchDeviceId, egui::TouchId)>,
    force: f32,
    pub blit: Option<Blit>,
    pub(crate) cursor: Option<BrushOutline>,
    probe_count: usize,
    probe_ops: usize,
    animated: bool,
}
impl Editor {
    pub fn new(img: RgbaImage, node: V, sub: Option<String>) -> Self {
        Self {
            surface: Surface::new(img),
            node,
            sub,
            notice: String::new(),
            brush: Brush::default(),
            tool: Tool::Brush,
            painting: false,
            ink: [255, 76, 82],
            thumbs: None,
            paint_segments: 0,
            fill: Fill {
                color: false,
                tolerance: 16,
                contiguous: true,
            },
            zoom: 1.,
            pan: Vec2::ZERO,
            gesture: None,
            pressure: true,
            contact: None,
            force: 1.,
            blit: None,
            cursor: None,
            probe_count: 0,
            probe_ops: 0,
            animated: false,
        }
    }
    pub fn open(base: &str, node: V, sub: Option<String>) -> Result<Self> {
        let (img, paint, flat) = super::layers::load(base, &node)?;
        let mut e = Self::new(img, node, sub);
        if flat {
            e.notice = "配套图层缺失，已打开合成图，旧笔迹无法单独擦除".into();
        }
        if !paint.tiles.is_empty() {
            e.surface.paint = paint;
            e.surface.refresh(0, 0, e.surface.width, e.surface.height);
        }
        Ok(e)
    }

    pub fn demo(node: V) -> Self {
        let mut e = Self::new(super::demo::sample(), node, None);
        // 圆心在前景山脊后方，取圆盘上部仍可见的区域作为魔棒种点。
        let sun = pos2(686., 165.);
        e.surface.fill(
            sun,
            Fill {
                color: true,
                tolerance: 12,
                contiguous: true,
            },
            false,
        );
        // 彩绘层上的小星群展示独立颜色和半透明边缘，清空彩绘不会影响太阳选区。
        let stars = [
            pos2(132., 141.),
            pos2(214., 73.),
            pos2(278., 129.),
            pos2(358., 93.),
            pos2(397., 153.),
        ];
        let b = Brush {
            radius: 1.2,
            strength: 0.55,
            ink: Some([142, 218, 255]),
            ..Default::default()
        };
        for p in stars.windows(2) {
            e.surface.line(p[0], p[1], b);
        }
        e.surface.finish();
        for p in stars {
            for (radius, strength) in [(13., 0.34), (4., 1.)] {
                e.surface.line(
                    p,
                    p,
                    Brush {
                        radius,
                        strength,
                        hardness: 0.35,
                        ink: Some([229, 250, 255]),
                        ..b
                    },
                );
            }
        }
        e.surface.finish();
        e
    }
    pub fn verify(&self) -> Result<()> {
        ensure!(
            self.animated
                && self.probe_count > 10
                && self.probe_ops == 6
                && self.paint_segments > 0
                && self.surface.dirty(),
            "未完成遮罩绘制测试"
        );
        println!(
            "mask_segments={} paint_segments={} width={} height={} orientations={} variable_pressure=true",
            self.probe_count - self.paint_segments,
            self.paint_segments,
            self.surface.width,
            self.surface.height,
            self.probe_ops
        );
        Ok(())
    }
    pub fn export(&self) -> Export {
        self.surface.export()
    }
    pub fn dirty(&self) -> bool {
        self.surface.dirty()
    }
    pub fn may_leave(&self) -> bool {
        !self.dirty()
            || rfd::MessageDialog::new()
                .set_title("遮罩编辑器")
                .set_description("要返回并放弃未应用的遮罩更改吗？")
                .set_buttons(rfd::MessageButtons::YesNo)
                .show()
                == rfd::MessageDialogResult::Yes
    }
    pub fn animate(&mut self, t: f32) {
        self.animated = true;
        self.probe_count += 1;
        // 真窗口计量覆盖每种方向并回到原始尺寸。按时间越过的阈值触发，
        // 不依赖帧率，也不跨两套坐标系插值笔触。
        let ops = [
            Orientation::Clockwise,
            Orientation::Horizontal,
            Orientation::Horizontal,
            Orientation::Counterclockwise,
            Orientation::Vertical,
            Orientation::Vertical,
        ];
        while self.probe_ops < ops.len() && t >= (self.probe_ops + 1) as f32 {
            self.end_gesture();
            self.surface.orient(ops[self.probe_ops]);
            self.probe_ops += 1;
        }
        self.zoom = 1. + (1. - (t * 1.8).cos()) * 0.35;
        self.pan = vec2(t.sin() * 110., (t * 2.).cos() * 45.);
        let point = pos2(
            self.surface.width as f32 * (0.5 + (t * 2.).cos() * 0.25),
            self.surface.height as f32 * (0.5 + (t * 3.).sin() * 0.25),
        );
        // 每秒切换笔触，每两秒切换图层。避免两种笔刷共用一次历史快照。
        self.painting = (t as u32 / 2) % 2 == 1;
        let erase = (t as u32) % 2 == 1;
        if self.painting {
            self.paint_segments += 1;
        }
        if let Some(Gesture::Stroke(_, _, b)) = self.gesture
            && (b.ink.is_some() != self.painting || b.erase != erase)
        {
            self.end_gesture();
        }
        let start = if let Some(Gesture::Stroke(_, p, _)) = self.gesture {
            p
        } else {
            point
        };
        let b = Brush {
            erase,
            ink: self.painting.then_some(self.ink),
            ..self.brush
        };
        let pressure = 0.60 + 0.35 * (t * 4.).sin();
        self.surface.pressure_line(
            start,
            point,
            b,
            if self.gesture.is_some() {
                self.force
            } else {
                pressure
            },
            pressure,
        );
        self.force = pressure;
        self.gesture = Some(Gesture::Stroke(Btn::Primary, point, b));
    }
    fn end_gesture(&mut self) {
        self.surface.finish();
        self.gesture = None;
        self.contact = None;
        self.force = 1.;
    }
    fn pointer(&mut self, ui: &Ui, area: Rect, target: Rect, scale: f32) {
        let pixel = |p: Pos2| ((p - target.min) / scale).to_pos2();
        // 同一帧可能收到多次移动甚至完整的按下/松开，不能只取最后坐标。
        let (space, events) = ui.input(|i| (i.key_down(Key::Space), i.events.clone()));
        for event in events {
            // egui-winit 对主触点还会紧跟一套模拟鼠标事件。以原始 Touch 为准，
            // 否则每次笔迹会被无压感的第二遍覆盖。无压力设备沿用原始笔刷。
            let previous = self.force;
            let event = match event {
                Event::Touch {
                    device_id,
                    id,
                    phase,
                    pos,
                    force,
                } => {
                    use egui::TouchPhase;
                    let key = (device_id, id);
                    if phase == TouchPhase::Start
                        && self.contact.is_none()
                        && self.gesture.is_none()
                        && area.contains(pos)
                    {
                        self.contact = Some(key);
                    }
                    if self.contact != Some(key) {
                        continue;
                    }
                    if phase == TouchPhase::Cancel {
                        self.end_gesture();
                        continue;
                    }
                    if self.pressure
                        && phase != TouchPhase::End
                        && let Some(value) = force.filter(|v| v.is_finite())
                    {
                        self.force = value.clamp(0., 1.);
                    }
                    if phase == TouchPhase::Move {
                        Event::PointerMoved(pos)
                    } else {
                        Event::PointerButton {
                            pos,
                            button: Btn::Primary,
                            pressed: phase == TouchPhase::Start,
                            modifiers: ui.input(|i| i.modifiers),
                        }
                    }
                }
                Event::PointerButton { .. } | Event::PointerMoved(_) if self.contact.is_some() => {
                    continue;
                }
                other => other,
            };
            match event {
                Event::PointerButton {
                    pos,
                    button,
                    pressed: true,
                    modifiers,
                    ..
                } if area.contains(pos) && self.gesture.is_none() => {
                    if button == Btn::Middle || space {
                        self.gesture = Some(Gesture::Pan(pos));
                    } else if target.contains(pos)
                        && matches!(button, Btn::Primary | Btn::Secondary)
                    {
                        if self.painting && modifiers.alt && button == Btn::Primary {
                            let p = pixel(pos);
                            let (x, y) = (
                                (p.x as usize).min(self.surface.width - 1),
                                (p.y as usize).min(self.surface.height - 1),
                            );
                            let [r, g, b, _] = self.surface.source.get_pixel(x as u32, y as u32).0;
                            self.ink = [r, g, b];
                            if self.surface.mode != Mode::Source
                                && self.surface.visible.paint
                                && let Some(tile) = self
                                    .surface
                                    .paint
                                    .tiles
                                    .get(&(x / TILE * TILE, y / TILE * TILE))
                            {
                                let [r, g, b, a] = tile[y % TILE * TILE + x % TILE];
                                self.ink = paint::mix(self.ink, [r, g, b], a);
                            }
                            continue;
                        }
                        if matches!(self.tool, Tool::Bucket | Tool::Wand) {
                            self.fill.color = self.tool == Tool::Wand;
                            self.surface
                                .fill(pixel(pos), self.fill, button == Btn::Secondary);
                            continue;
                        }
                        let brush = Brush {
                            ink: self.painting.then_some(self.ink),
                            erase: self.tool == Tool::Eraser || button == Btn::Secondary,
                            ..self.brush
                        };
                        let p = pixel(pos);
                        self.surface
                            .pressure_line(p, p, brush, self.force, self.force);
                        self.gesture = Some(Gesture::Stroke(button, p, brush));
                    }
                }
                Event::PointerMoved(pos) => match &mut self.gesture {
                    Some(Gesture::Pan(prev)) => {
                        self.pan += pos - *prev;
                        *prev = pos;
                    }
                    Some(Gesture::Stroke(_, p, b)) => {
                        let end = pixel(pos);
                        self.surface
                            .pressure_line(*p, end, *b, previous, self.force);
                        *p = end;
                    }
                    _ => {}
                },
                Event::PointerButton {
                    pos,
                    button,
                    pressed: false,
                    ..
                } => {
                    if let Some(Gesture::Stroke(btn, last, b)) = self.gesture {
                        if btn != button {
                            continue;
                        }
                        self.surface
                            .pressure_line(last, pixel(pos), b, previous, self.force);
                    }
                    self.end_gesture();
                }
                Event::PointerGone | Event::WindowFocused(false) => self.end_gesture(),
                _ => {}
            }
        }
    }
    pub fn show(&mut self, ui: &mut Ui, busy: bool, can_upload: bool) -> Option<Action> {
        self.blit = None;
        self.cursor = None;
        let ctx = ui.ctx().clone();
        let mut action = None;
        let (w, h) = (self.surface.width, self.surface.height);
        let mut fit = false;
        let mut orientation = None;
        let mut actual = false;
        let mut mode = self.surface.mode;
        let mut opacity = self.surface.opacity;
        let mut visible = self.surface.visible;
        let mut undo = false;
        let mut redo = false;
        if !busy && !self.animated && !ctx.egui_wants_keyboard_input() {
            ctx.input(|i| {
                let command = i.modifiers.command;
                if i.key_pressed(Key::Escape) {
                    action = Some(Action::Back);
                }
                if can_upload && command && i.key_pressed(Key::S) {
                    action = Some(Action::Apply);
                }
                undo = command && !i.modifiers.shift && i.key_pressed(Key::Z);
                redo = command
                    && (i.key_pressed(Key::Y) || i.modifiers.shift && i.key_pressed(Key::Z));
                if !command {
                    if i.key_pressed(Key::P) {
                        self.painting = true;
                        self.tool = Tool::Brush;
                        visible.paint = true;
                        mode = Mode::Overlay;
                    }
                    if i.key_pressed(Key::B) {
                        self.painting = false;
                        visible.mask = true;
                        mode = Mode::Overlay;
                        self.tool = Tool::Brush;
                    }
                    if i.key_pressed(Key::E) {
                        self.tool = Tool::Eraser;
                    }
                    if i.key_pressed(Key::G) {
                        self.painting = false;
                        visible.mask = true;
                        mode = Mode::Overlay;
                        self.tool = Tool::Bucket;
                    }
                    if i.key_pressed(Key::W) {
                        self.painting = false;
                        visible.mask = true;
                        mode = Mode::Overlay;
                        self.tool = Tool::Wand;
                    }
                    if i.key_pressed(Key::M) {
                        mode = if mode == Mode::Overlay {
                            Mode::Mask
                        } else {
                            Mode::Overlay
                        };
                    }
                    if i.key_pressed(Key::OpenBracket) {
                        self.brush.radius = (self.brush.radius / 1.15).max(0.5);
                    }
                    if i.key_pressed(Key::CloseBracket) {
                        self.brush.radius = (self.brush.radius * 1.15).min(512.);
                    }
                    if i.key_pressed(Key::R) {
                        orientation = Some(if i.modifiers.shift {
                            Orientation::Counterclockwise
                        } else {
                            Orientation::Clockwise
                        });
                    }
                    if i.key_pressed(Key::H) {
                        orientation = Some(Orientation::Horizontal);
                    }
                    if i.key_pressed(Key::V) {
                        orientation = Some(Orientation::Vertical);
                    }
                    fit = i.key_pressed(Key::F);
                }
            });
        }
        Panel::top("mask_bar").exact_size(54.).show(ui, |ui| {
            if busy || self.animated {
                ui.disable();
            }
            ui.horizontal_centered(|ui| {
                ui.add_space(8.);
                if ui.button("返回画布  Esc").clicked() {
                    action = Some(Action::Back);
                }
                ui.separator();
                ui.heading("遮罩编辑器");
                ui.weak(format!("LoadImage  #{}", key(&self.node["id"])));
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    ui.add_space(7.);
                    if ui
                        .add_enabled(
                            can_upload,
                            Button::new(
                                RichText::new("应用到节点   Ctrl+S")
                                    .color(C::WHITE)
                                    .strong(),
                            )
                            .fill(C::from_rgb(44, 100, 208)),
                        )
                        .on_disabled_hover_text("离线模式下可以导出本地 PNG")
                        .on_hover_text(if self.surface.paint.tiles.is_empty() {
                            "上传一张新的透明 PNG，原文件不变"
                        } else {
                            "上传原图与遮罩、彩绘层、彩绘合成和最终透明 PNG 四份文件"
                        })
                        .clicked()
                    {
                        action = Some(Action::Apply);
                    }
                    if ui.button("导出 PNG…").clicked() {
                        action = Some(Action::Export);
                    }
                });
            });
        });
        Panel::bottom("mask_status").exact_size(34.).show(ui, |ui| {
            ui.horizontal_centered(|ui| {
                ui.add_space(8.);
                ui.colored_label(C::from_rgb(121, 211, 180), "●  CPU");
                ui.separator();
                ui.label(format!("{w} × {h}"));
                ui.separator();
                let msg = if !self.notice.is_empty() {
                    &self.notice
                } else {
                    "左键绘制   ·   右键擦除   ·   滚轮缩放   ·   中键或空格拖动"
                };
                ui.add(egui::Label::new(msg).truncate()).on_hover_text(msg);
            });
        });
        Panel::left("mask_tools")
            .exact_size(246.)
            .resizable(false)
            .show(ui, |ui| {
                if busy {
                    ui.disable();
                }
                egui::ScrollArea::vertical().show(ui, |ui| {
                    egui::Frame::NONE.inner_margin(12).show(ui, |ui| {
                        ui.set_width(210.);
                        ui.spacing_mut().item_spacing = vec2(6., 6.);
                        self.layers(ui, &mut visible, &mut mode);
                        ui.separator();
                        ui.horizontal(|ui| {
                            // 侧栏可用宽度 210 点。局部收窄内边距，保留完整的
                            // 中文按钮文字和 28 点的点击高度，不挤压下方画笔控件。
                            ui.spacing_mut().button_padding.x = 4.;
                            ui.spacing_mut().item_spacing.x = 4.;
                            for (op, label, hint) in [
                                (
                                    Orientation::Counterclockwise,
                                    "左转",
                                    "逆时针 90°   Shift+R",
                                ),
                                (Orientation::Clockwise, "右转", "顺时针 90°   R"),
                                (Orientation::Horizontal, "水平翻转", "左右镜像   H"),
                                (Orientation::Vertical, "垂直翻转", "上下镜像   V"),
                            ] {
                                if ui.button(label).on_hover_text(hint).clicked() {
                                    orientation = Some(op);
                                }
                            }
                        });
                        ui.separator();
                        ui.label(RichText::new("绘制工具").size(16.).strong());
                        ui.horizontal(|ui| {
                            if ui
                                .selectable_label(
                                    self.tool == Tool::Brush && !self.painting,
                                    "遮罩 B",
                                )
                                .clicked()
                            {
                                self.tool = Tool::Brush;
                                self.painting = false;
                                visible.mask = true;
                                mode = Mode::Overlay;
                            }
                            if ui
                                .selectable_label(
                                    self.tool == Tool::Brush && self.painting,
                                    "彩笔 P",
                                )
                                .clicked()
                            {
                                self.tool = Tool::Brush;
                                self.painting = true;
                                visible.paint = true;
                                mode = Mode::Overlay;
                            }
                            ui.selectable_value(&mut self.tool, Tool::Eraser, "橡皮   E");
                        });
                        ui.horizontal(|ui| {
                            let bucket =
                                ui.selectable_value(&mut self.tool, Tool::Bucket, "填充   G");
                            let wand = ui.selectable_value(&mut self.tool, Tool::Wand, "魔棒   W");
                            if bucket.clicked() || wand.clicked() {
                                visible.mask = true;
                                mode = Mode::Overlay;
                            }
                        });
                        if matches!(self.tool, Tool::Bucket | Tool::Wand) {
                            self.painting = false;
                            ui.label(if self.tool == Tool::Wand {
                                "原图颜色容差"
                            } else {
                                "遮罩容差"
                            });
                            ui.add(egui::Slider::new(&mut self.fill.tolerance, 0..=255));
                            ui.checkbox(&mut self.fill.contiguous, "仅相邻像素");
                            ui.weak("左键添加选区，右键减去选区");
                        } else {
                            if self.painting {
                                self.palette(ui);
                            }
                            ui.checkbox(&mut self.pressure, "笔压控制半径和强度")
                                .on_hover_text("设备上报压力时生效。鼠标使用下方设置。");
                            ui.label("半径   [  ]");
                            ui.add(
                                egui::Slider::new(&mut self.brush.radius, 0.5..=512.)
                                    .logarithmic(true)
                                    .suffix(" px"),
                            );
                            ui.label("硬度");
                            ui.add(
                                egui::Slider::new(&mut self.brush.hardness, 0.0..=1.)
                                    .fixed_decimals(2),
                            );
                            ui.label("强度");
                            ui.add(
                                egui::Slider::new(&mut self.brush.strength, 0.01..=1.)
                                    .fixed_decimals(2),
                            );
                        }
                        ui.separator();
                        ui.label(
                            RichText::new(if self.painting {
                                "彩绘层"
                            } else {
                                "遮罩层"
                            })
                            .size(16.)
                            .strong(),
                        );
                        ui.horizontal(|ui| {
                            undo |= ui
                                .add_enabled(!self.surface.undo.is_empty(), Button::new("撤销"))
                                .clicked();
                            redo |= ui
                                .add_enabled(!self.surface.redo.is_empty(), Button::new("重做"))
                                .clicked();
                        });
                        ui.horizontal(|ui| {
                            if self.painting {
                                if ui.button("清空彩绘").clicked() {
                                    self.end_gesture();
                                    self.surface.clear_paint();
                                }
                                return;
                            }
                            if ui.button("反选").clicked() {
                                self.surface.transform(|m| 255 - m);
                            }
                            if ui.button("全选").clicked() {
                                self.surface.transform(|_| 255);
                            }
                            if ui.button("清空").clicked() {
                                self.surface.transform(|_| 0);
                            }
                        });
                        ui.separator();
                        ui.label(RichText::new("显示   M").size(16.).strong());
                        ui.horizontal(|ui| {
                            ui.selectable_value(&mut mode, Mode::Overlay, "叠加");
                            ui.selectable_value(&mut mode, Mode::Mask, "黑白");
                            ui.selectable_value(&mut mode, Mode::Source, "原图");
                        });
                        ui.horizontal(|ui| {
                            ui.selectable_value(&mut visible.tint, Tint::Rose, "红");
                            ui.selectable_value(&mut visible.tint, Tint::Black, "黑");
                            ui.selectable_value(&mut visible.tint, Tint::White, "白");
                            ui.selectable_value(&mut visible.tint, Tint::Negative, "反色");
                        });
                        ui.label("叠加不透明度");
                        ui.add_enabled(
                            mode == Mode::Overlay,
                            egui::Slider::new(&mut opacity, 0..=255),
                        );
                        ui.separator();
                        ui.horizontal(|ui| {
                            fit |= ui.button("适应   F").clicked();
                            actual = ui.button("100%").clicked();
                        });
                        ui.weak(if self.surface.paint.tiles.is_empty() {
                            "应用上传一张透明 PNG"
                        } else {
                            "应用上传 4 张分层 PNG，导出只保存合成图"
                        });
                    });
                });
            });
        if undo || redo {
            self.end_gesture();
            self.surface.history(redo);
        } else if let Some(op) = orientation {
            self.end_gesture();
            self.surface.orient(op);
            fit = true;
        }
        // 前面的工具栏可能在本帧内交换了宽高，不能用旧尺寸合成或命中。
        let (new_w, new_h) = (self.surface.width, self.surface.height);
        fit |= (w, h) != (new_w, new_h);
        let (w, h) = (new_w, new_h);
        if mode != self.surface.mode
            || opacity != self.surface.opacity
            || visible != self.surface.visible
        {
            self.surface.visible = visible;
            self.surface.mode = mode;
            self.surface.opacity = opacity;
            self.surface.refresh(0, 0, w, h);
        }
        egui::CentralPanel::default()
            .frame(egui::Frame::NONE.fill(C::from_rgb(17, 19, 24)))
            .show(ui, |ui| {
                let area = ui.max_rect();
                let fit_scale = ((area.width() - 48.) / w as f32)
                    .min((area.height() - 48.) / h as f32)
                    .max(0.001);
                if fit || actual {
                    self.pan = Vec2::ZERO;
                    self.zoom = if actual {
                        1. / (fit_scale * ctx.pixels_per_point())
                    } else {
                        1.
                    };
                }
                let hover = ctx.pointer_hover_pos().filter(|p| area.contains(*p));
                if let Some(p) = hover
                    && !busy
                    && self.gesture.is_none()
                {
                    let delta = ui.input(|i| i.smooth_scroll_delta().y);
                    if delta != 0. {
                        let old = self.zoom;
                        self.zoom = (old * (delta * 0.003).exp()).clamp(0.05, 256.);
                        let rel = p - area.center();
                        self.pan = rel - (rel - self.pan) * (self.zoom / old);
                    }
                }
                let scale = fit_scale * self.zoom;
                let size = vec2(w as f32, h as f32) * scale;
                let target = Rect::from_center_size(area.center() + self.pan, size);
                if !busy && !self.animated {
                    self.pointer(ui, area, target, scale);
                }
                let limit = ((area.size() + size) * 0.5 - Vec2::splat(16.)).max(Vec2::ZERO);
                self.pan = self.pan.clamp(-limit, limit);
                let target = Rect::from_center_size(area.center() + self.pan, size);
                ui.painter().rect_stroke(
                    target.expand(1.),
                    1,
                    (1., C::from_gray(67)),
                    egui::StrokeKind::Outside,
                );
                let cursor = if self.animated {
                    if let Some(Gesture::Stroke(_, p, _)) = self.gesture {
                        Some(target.min + p.to_vec2() * scale)
                    } else {
                        None
                    }
                } else {
                    hover
                };
                if let Some(p) = cursor
                    && !busy
                {
                    if matches!(self.gesture, Some(Gesture::Pan(_))) {
                        ctx.set_cursor_icon(egui::CursorIcon::Grabbing);
                    } else {
                        ctx.set_cursor_icon(egui::CursorIcon::Crosshair);
                        if matches!(self.tool, Tool::Brush | Tool::Eraser) {
                            self.cursor = Some(BrushOutline(
                                p,
                                self.brush.radius * scale * self.force,
                                area,
                            ));
                        }
                    }
                }
                self.blit = Some(Blit {
                    playhead: None,
                    image: self.surface.pixels.clone(),
                    target,
                    clip: area.intersect(ui.clip_rect()),
                });
            });
        // 工具栏比画布先布局。落笔后补绘一帧，让静止指针下的缩略图也能更新。
        if self
            .thumbs
            .as_ref()
            .is_some_and(|(rev, _)| *rev != self.surface.revision)
        {
            ctx.request_repaint();
        }
        if action.is_some() {
            self.end_gesture();
        }
        action
    }
}

/// 将轮廓从编辑器分离，工作线程只读取本帧几何信息，不接触笔画历史。
#[derive(Clone, Copy, PartialEq)]
pub(crate) struct BrushOutline(Pos2, f32, Rect);

impl BrushOutline {
    /// 复用旧画面时，擦除与绘制必须使用同一裁剪和取整规则。
    pub(crate) fn rows(self, ppp: f32) -> std::ops::Range<usize> {
        let Self(center, r, area) = self;
        let y = center.y * ppp;
        let r = (r * ppp).max(2.);
        (area.top() * ppp).max(y - r - 2.) as usize..(area.bottom() * ppp).min(y + r + 3.) as usize
    }

    /// 主图合成后再画双线圈，避免在纯黑和纯白的遮罩视图中看不清。
    /// 所有距离都相对整窗计算，只在写入条带时换算局部行号。
    pub(crate) fn draw(self, dest: &mut [[u8; 4]], width: usize, ppp: f32, first: usize) {
        let Self(center, r, area) = self;
        let x = center.x * ppp;
        let y = center.y * ppp;
        let r = (r * ppp).max(2.);
        let x0 = (area.left() * ppp) as usize;
        let x1 = ((area.right() * ppp) as usize).min(width);
        let rows = self.rows(ppp);
        for row in rows.start.max(first)..rows.end.min(first + dest.len() / width) {
            let dy = row as f32 + 0.5 - y;
            let sq = dy * dy;
            let limit = ((r + 2.).powi(2) - sq).max(0.).sqrt();
            let inner = ((r - 2.).powi(2) - sq).max(0.).sqrt();
            for (a, b) in [(x - limit, x - inner), (x + inner, x + limit)] {
                for col in (a as usize).max(x0)..(b.ceil() as usize).min(x1) {
                    let d = (((col as f32 + 0.5 - x).powi(2) + sq).sqrt() - r).abs();
                    if d < 1.7 {
                        dest[(row - first) * width + col] =
                            if d < 0.8 { [255; 4] } else { [17, 17, 17, 255] };
                    }
                }
            }
        }
    }
}

impl Editor {
    /// 使用软件纹理缓存缩略图。按纵横比居中采样，棋盘格表示该像素没有彩绘。
    fn thumbnails(&mut self, ctx: &egui::Context) -> egui::TextureId {
        let s = &self.surface;
        if let Some((rev, t)) = &self.thumbs
            && *rev == s.revision
        {
            return t.id();
        }
        const W: usize = 84;
        const H: usize = 52;
        let mut atlas = ColorImage::filled([W, 3 * H], C::from_gray(24));
        let scale = (W as f32 / s.width as f32).min(H as f32 / s.height as f32);
        let (w, h) = (
            ((s.width as f32 * scale).round() as usize).clamp(1, W),
            ((s.height as f32 * scale).round() as usize).clamp(1, H),
        );
        let pixels = atlas.pixels_mut();
        for j in 0..h {
            for i in 0..w {
                let x = (2 * i + 1) * s.width / (2 * w);
                let y = (2 * j + 1) * s.height / (2 * h);
                let at = (j + (H - h) / 2) * W + i + (W - w) / 2;
                pixels[at] = C::from_gray(s.values[y * s.width + x]);
                let bg = [if (i / 6 + j / 6) % 2 == 0 { 65 } else { 100 }; 3];
                let [r, g, b] =
                    if let Some(tile) = s.paint.tiles.get(&(x / TILE * TILE, y / TILE * TILE)) {
                        let [r, g, b, a] = tile[y % TILE * TILE + x % TILE];
                        paint::mix(bg, [r, g, b], a)
                    } else {
                        bg
                    };
                pixels[W * H + at] = C::from_rgb(r, g, b);
                let [r, g, b, _] = s.source.get_pixel(x as u32, y as u32).0;
                pixels[2 * W * H + at] = C::from_rgb(r, g, b);
            }
        }
        let t = ctx.load_texture("mask_layers", atlas, egui::TextureOptions::LINEAR);
        let id = t.id();
        self.thumbs = Some((s.revision, t));
        id
    }

    fn layers(&mut self, ui: &mut Ui, v: &mut Visible, mode: &mut Mode) {
        ui.horizontal(|ui| {
            ui.label(RichText::new("图层").size(16.).strong());
            ui.weak("勾选控制预览");
        });
        let atlas = self.thumbnails(ui.ctx());
        for (i, (name, show)) in [
            ("遮罩", &mut v.mask),
            ("彩绘", &mut v.paint),
            ("原图", &mut v.base),
        ]
        .into_iter()
        .enumerate()
        {
            ui.horizontal(|ui| {
                if ui.checkbox(show, "").changed() {
                    *mode = Mode::Overlay;
                }
                let (rect, thumb) = ui.allocate_exact_size(vec2(44., 28.), egui::Sense::click());
                ui.painter().image(
                    atlas,
                    rect,
                    Rect::from_min_max(pos2(0., i as f32 / 3.), pos2(1., (i + 1) as f32 / 3.)),
                    C::WHITE,
                );
                let active = i == usize::from(self.painting);
                if i < 2 {
                    if ui
                        .selectable_label(
                            active,
                            if active {
                                format!("{name}   ·   编辑中")
                            } else {
                                format!("{name}   ·   切换")
                            },
                        )
                        .clicked()
                        || thumb.clicked()
                    {
                        self.end_gesture();
                        self.painting = i == 1;
                        if self.tool != Tool::Eraser {
                            self.tool = Tool::Brush;
                        }
                        *mode = Mode::Overlay;
                        *show = true;
                    }
                } else {
                    ui.weak("原图   ·   查看");
                    if thumb.clicked() {
                        *mode = Mode::Source;
                    }
                }
            });
        }
    }

    /// 内联调色避免颜色弹窗和最后一层软件合成的图像重叠。
    fn palette(&mut self, ui: &mut Ui) {
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 4.;
            for color in [
                [255, 76, 82],
                [255, 168, 77],
                [255, 225, 114],
                [67, 220, 163],
                [85, 177, 255],
                [182, 127, 252],
                [255, 255, 255],
                [20, 22, 29],
            ] {
                let [r, g, b] = color;
                let (rect, resp) = ui.allocate_exact_size(vec2(21., 21.), egui::Sense::click());
                ui.painter()
                    .rect_filled(rect.shrink(2.), 4, C::from_rgb(r, g, b));
                if self.ink == color {
                    ui.painter()
                        .rect_stroke(rect, 5, (1., C::WHITE), egui::StrokeKind::Inside);
                }
                if resp.clicked() {
                    self.ink = color;
                }
            }
        });
        ui.horizontal(|ui| {
            let [r, g, b] = self.ink;
            ui.colored_label(C::from_rgb(r, g, b), "■");
            for (c, label) in self.ink.iter_mut().zip(["R", "G", "B"]) {
                ui.add(egui::DragValue::new(c).range(0..=255).prefix(label));
            }
        });
        ui.weak("Alt + 单击从画面取色");
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn demo_selects_visible_sun_without_foreground() {
        let editor = Editor::demo(V::Null);
        let values = &editor.surface.values;
        assert_eq!(values[165 * 1120 + 686], 255);
        assert_eq!(values[216 * 1120 + 686], 0);
        let selected = values.iter().filter(|&&v| v == 255).count();
        assert!((5000..17000).contains(&selected), "意外选区 {selected}");
    }
}

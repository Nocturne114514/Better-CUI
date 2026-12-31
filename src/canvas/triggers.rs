//! LoRA Manager 触发词画布控件。点击、滚轮、成员弹窗共用一份布局。
//! 滚动位置、热区和步长均为界面状态，只有编辑结果写入工作流。
use super::*;
use anyhow::{Context, Result, ensure};
use serde_json::json;

const FIELD: &str = "toggle_trigger_words";
const WEIGHT: &str = "allow_strength_adjustment";

fn step(ctx: &egui::Context) -> f64 {
    ctx.data(|d| d.get_temp::<f64>(egui::Id::unique("lm-wheel-step")))
        .unwrap_or(0.02)
}

pub fn sensitivity(ui: &mut Ui) {
    let mut value = step(ui.ctx());
    ui.horizontal(|ui| {
        ui.label("滚轮步长");
        if ui
            .add(
                egui::Slider::new(&mut value, 0.01..=0.10)
                    .step_by(0.01)
                    .fixed_decimals(2),
            )
            .on_hover_text("悬停在画布触发词上滚动，调整强度。此设置仅在本次会话生效。")
            .changed()
        {
            ui.ctx()
                .data_mut(|d| d.insert_temp(egui::Id::unique("lm-wheel-step"), value));
        }
    });
}

/// 同一帧内可能出现多次不同方向的滚动。每一步都要先限幅，不能先求和，
/// 否则从零开始向下再向上滚动会错误地停在零。
pub enum Edit {
    Toggle,
    Child(usize),
    Wheel(Vec<f64>),
}
impl Edit {
    pub fn apply(&self, node: &mut V, row: usize) -> Result<bool> {
        ensure!(node["type"] == extensions::TRIGGER, "触发词节点已变化");
        let keys = extensions::keys(node).context("无法识别触发词")?;
        let values = &node["widgets_values"];
        ensure!(
            crate::controls::local(node, &keys, values, FIELD).is_some(),
            "触发词由上游提供"
        );
        if matches!(self, Self::Wheel(_)) {
            ensure!(weighted(node, &keys), "未启用本地强度调节");
        }
        let slot = keys.iter().position(|k| k == FIELD).context("缺少触发词")?;
        let tag = node["widgets_values"][slot]
            .get_mut(row)
            .context("触发词索引无效")?;
        ensure!(tag.is_object(), "无法识别触发词");
        match self {
            Self::Toggle => tag["active"] = json!(tag["active"] != true),
            Self::Child(i) => {
                let item = tag["items"]
                    .get_mut(*i)
                    .filter(|v| v.is_object())
                    .context("组内成员已变化")?;
                item["active"] = json!(item["active"] != true);
            }
            Self::Wheel(steps) => {
                let mut value = if tag["strength"].is_null() {
                    1.
                } else {
                    extensions::number(&tag["strength"]).context("无效触发词强度")?
                };
                for delta in steps {
                    value = (value + delta).max(0.);
                }
                ensure!(value.is_finite(), "无效触发词强度");
                if tag["strength"].as_f64() == Some(value) {
                    return Ok(false);
                }
                tag["strength"] = json!(value);
            }
        }
        Ok(true)
    }
}

fn weighted(n: &V, keys: &[String]) -> bool {
    crate::controls::local(n, keys, &n["widgets_values"], WEIGHT).is_some_and(|v| v == true)
}

/// 只保存稳定的定位信息，避免子图切换或后端回包后将一次点击套到别的词。
#[derive(Clone)]
pub(super) struct Hit {
    pub node: usize,
    pub row: usize,
    pub edit: bool,
    id: String,
    name: String,
    group: bool,
    anchor: Rect,
}
impl Hit {
    fn same(&self, other: &Self) -> bool {
        self.node == other.node
            && self.row == other.row
            && self.id == other.id
            && self.name == other.name
    }
}

struct Chip {
    row: usize,
    rect: Rect,
    edit: Option<Rect>,
    width: f32,
    word: std::sync::Arc<egui::Galley>,
    count: String,
    weight: String,
    mixed: bool,
    active: bool,
}
struct Flow<'a> {
    area: Rect,
    tags: &'a [V],
    chips: Vec<Chip>,
    scroll: f32,
    limit: f32,
    weighted: bool,
}
impl<'a> Flow<'a> {
    /// 标签文字允许截断，强度、成员数量和编辑按钮预留固定宽度。权重变化
    /// 不会使标签左右跳动。内容过多时可在行间或节点右侧滚动。
    fn new(p: &Painter, n: &'a V, area: Rect, z: f32, scroll: f32) -> Option<Self> {
        if z <= 0.4 || !area.is_positive() || area.height() <= 30. * z {
            return None;
        }
        let keys = extensions::keys(n)?;
        let tags = crate::controls::local(n, &keys, &n["widgets_values"], FIELD)?.as_array()?;
        let weighted = weighted(n, &keys);
        let width = area.width() - 9. * z;
        if width < 32. * z {
            return None;
        }
        let mut at = area.min;
        let mut chips = Vec::new();
        for (row, item) in tags.iter().enumerate() {
            let Some(name) = item["text"].as_str() else {
                continue;
            };
            let active = item["active"] == true;
            let items = list(&item["items"]);
            let group = items.len() > 1;
            let enabled = items.iter().filter(|child| child["active"] == true).count();
            let count = if group {
                format!("{enabled}/{}", items.len())
            } else {
                String::new()
            };
            let weight = if weighted {
                format!("{:.2}", extensions::number(&item["strength"]).unwrap_or(1.))
            } else {
                String::new()
            };
            let word = p.layout_no_wrap(
                name.chars().take(64).collect(),
                FontId::proportional((12. * z).round()),
                if active { FG } else { DIM },
            );
            let suffix = (if group { 58. } else { 0. } + if weighted { 43. } else { 0. }) * z;
            let w = (word.size().x.min(140. * z) + 25. * z + suffix).min(width);
            if at.x + w > area.left() + width + 0.1 {
                at.x = area.left();
                at.y += 30. * z;
            }
            let rect = Rect::from_min_size(at, vec2(w, 25. * z));
            let edit = group
                .then(|| Rect::from_min_max(pos2(rect.right() - 21. * z, rect.top()), rect.max));
            chips.push(Chip {
                row,
                rect,
                edit,
                word,
                width: (w - 24. * z - suffix).max(0.),
                count,
                weight,
                mixed: group && enabled != items.len(),
                active,
            });
            at.x += w + 5. * z;
        }
        let limit = chips
            .last()
            .map_or(0., |c| ((c.rect.bottom() - area.bottom()) / z).max(0.));
        let scroll = scroll.clamp(0., limit);
        let shift = vec2(0., -scroll * z);
        chips.retain_mut(|chip| {
            chip.rect = chip.rect.translate(shift);
            chip.edit = chip.edit.map(|r| r.translate(shift));
            chip.rect.intersects(area)
        });
        Some(Self {
            area,
            tags,
            chips,
            scroll,
            limit,
            weighted,
        })
    }
    fn hit(&self, pos: Pos2) -> Option<&Chip> {
        if !self.area.contains(pos) {
            return None;
        }
        self.chips.iter().find(|c| c.rect.contains(pos))
    }
}

#[derive(Default)]
pub(crate) struct State {
    /// 按节点 ID 保存，缩放时用世界单位保留原有滚动位置。
    scroll: HashMap<String, f32>,
    wheel: bool,
    menu: Option<Hit>,
    open: Option<Hit>,
    anchored: bool,
    /// 只有内置回放启用，使用实际标签、编辑按钮和第二个子项的几何中心。
    pub(crate) probe: Option<[Option<Pos2>; 3]>,
    #[cfg(test)]
    pub(crate) targets: Vec<(usize, usize, Rect, Option<Rect>)>,
}
impl State {
    pub(super) fn begin(&mut self) {
        self.anchored = false;
        if let Some(hits) = &mut self.probe {
            *hits = [None; 3];
        }
        #[cfg(test)]
        self.targets.clear();
    }
    pub(super) fn close(&mut self) {
        self.open = None;
        self.menu = None;
    }
    #[cfg(test)]
    pub(crate) fn is_open(&self) -> bool {
        self.open.is_some()
    }
    pub(crate) fn dismiss(&mut self) -> bool {
        self.open.take().is_some()
    }
    pub(super) fn menu(&mut self, hit: Option<Hit>) {
        self.menu = hit;
        self.open = None;
    }
    pub(super) fn toggle(&mut self, hit: Hit) {
        if self.open.as_ref().is_some_and(|old| old.same(&hit)) {
            self.open = None;
        } else {
            self.open = Some(hit);
            self.anchored = true;
        }
    }
    pub(super) fn context(&mut self, ui: &mut Ui) -> bool {
        let Some(tag) = self.menu.clone() else {
            return false;
        };
        if ui.button("复制触发词").clicked() {
            ui.ctx().copy_text(tag.name.clone());
            ui.close();
        }
        if tag.group && ui.button("编辑词组…").clicked() {
            self.toggle(tag);
            ui.close();
        }
        true
    }

    pub(super) fn paint(
        &mut self,
        p: &Painter,
        idx: usize,
        n: &V,
        area: Rect,
        z: f32,
        pos: Option<Pos2>,
    ) -> Option<Hit> {
        let id = key(&n["id"]);
        let flow = Flow::new(p, n, area, z, self.scroll.get(&id).copied().unwrap_or(0.))?;
        let p = p.with_clip_rect(p.clip_rect().intersect(area));
        if flow.tags.is_empty() {
            label(
                &p,
                area.min + vec2(5., 12.) * z,
                "连接 LoRA 后点击同步",
                12. * z,
                DIM,
                false,
            );
        }
        if flow.limit > 0. {
            let height = (area.height().powi(2) / (area.height() + flow.limit * z)).max(9. * z);
            let y = area.top() + (area.height() - height) * flow.scroll / flow.limit;
            p.rect_filled(
                Rect::from_min_size(pos2(area.right() - 5. * z, y), vec2(4., height / z) * z),
                2,
                DIM,
            );
        }
        let mut hit = None;
        for c in &flow.chips {
            let rect = c.rect;
            if idx == 5
                && c.row == 0
                && let Some(hits) = &mut self.probe
            {
                hits[0] = Some(rect.center());
                hits[1] = c.edit.map(|r| r.center());
            }
            let hot = pos.is_some_and(|at| rect.contains(at));
            let editing = pos.is_some_and(|at| c.edit.is_some_and(|r| r.contains(at)));
            let center = rect.left_center();
            #[cfg(test)]
            self.targets.push((idx, c.row, rect, c.edit));
            p.rect_filled(
                rect,
                10. * z,
                if c.active {
                    C::from_rgb(47, 75, 105)
                } else {
                    C::from_rgb(32, 35, 42)
                },
            );
            if hot || c.mixed {
                p.rect_stroke(
                    rect,
                    10. * z,
                    (1., if hot { BLUE } else { DIM.gamma_multiply(0.55) }),
                    StrokeKind::Inside,
                );
            }
            p.circle_filled(
                center + vec2(9., 0.) * z,
                3. * z,
                if c.active { BLUE } else { C::from_gray(93) },
            );
            let left = rect.left() + 17. * z;
            if c.width > 0. {
                p.with_clip_rect(p.clip_rect().intersect(Rect::from_min_max(
                    pos2(left, rect.top()),
                    pos2(left + c.width + 2. * z, rect.bottom()),
                )))
                .galley(
                    pos2(left, center.y - c.word.size().y / 2.),
                    c.word.clone(),
                    FG,
                );
            }
            let mut right = rect.right() - 6. * z;
            if let Some(edit) = c.edit {
                for dx in [-4., 0., 4.] {
                    p.circle_filled(
                        edit.center() + vec2(dx, 0.) * z,
                        1.2 * z,
                        if editing { BLUE } else { FG },
                    );
                }
                right = edit.left();
            }
            if !c.weight.is_empty() && right - left > 35. * z {
                let badge =
                    Rect::from_center_size(pos2(right - 18. * z, center.y), vec2(36., 18.) * z);
                p.rect_filled(badge, 5, C::from_black_alpha(65));
                p.text(
                    badge.center(),
                    Align2::CENTER_CENTER,
                    &c.weight,
                    FontId::proportional((11. * z).round()),
                    if c.active { FG } else { DIM },
                );
                right -= 41. * z;
            }
            if !c.count.is_empty() && right - left > 25. * z {
                label(
                    &p,
                    pos2(right - 4. * z, center.y),
                    &c.count,
                    11. * z,
                    if c.mixed { C::LIGHT_YELLOW } else { DIM },
                    true,
                );
            }
            if hot
                || self
                    .open
                    .as_ref()
                    .is_some_and(|t| t.node == idx && t.row == c.row)
            {
                let tag = Hit {
                    node: idx,
                    row: c.row,
                    edit: editing,
                    id: id.clone(),
                    name: text(&flow.tags[c.row]["text"]).to_owned(),
                    group: c.edit.is_some(),
                    anchor: rect,
                };
                if tag.group && self.open.as_ref().is_some_and(|t| t.same(&tag)) {
                    self.anchored = true;
                    self.open = Some(tag.clone());
                }
                if hot {
                    hit = Some(tag);
                }
            }
        }
        hit
    }

    /// 弹窗锚定当前画布的组。分组重排、关闭节点、跨页或目标离开视口时丢弃，
    /// 避免悬空的行号继续改写另一个节点。群组关闭时也可预先选好成员。
    pub(super) fn popup(&mut self, ctx: &egui::Context, nodes: &[V]) -> Option<Action> {
        if !self.anchored {
            self.open = None;
            return None;
        }
        let target = self.open.as_ref()?;
        let n = nodes.get(target.node)?;
        let keys = extensions::keys(n)?;
        let tag = &crate::controls::local(n, &keys, &n["widgets_values"], FIELD)?[target.row];
        let items = list(&tag["items"]);
        let count = items.iter().filter(|v| v["active"] == true).count();
        let mut child = None;
        let mut open = true;
        let response = egui::Window::new("编辑词组")
            .id(egui::Id::unique("trigger-members"))
            .collapsible(false)
            .resizable(false)
            .fixed_pos(target.anchor.left_bottom() + vec2(0., 4.))
            .open(&mut open)
            .show(ctx, |ui| {
                ui.set_width(294.);
                ui.add(egui::Label::new(&target.name).truncate())
                    .on_hover_text(&target.name);
                ui.weak(format!("{count}/{} 已启用", items.len()));
                egui::ScrollArea::vertical()
                    .max_height(242.)
                    .show(ui, |ui| {
                        ui.horizontal_wrapped(|ui| {
                            for (i, item) in items.iter().enumerate() {
                                let word = text(&item["text"]);
                                let label: String = word.chars().take(36).collect();
                                let response = ui
                                    .selectable_label(item["active"] == true, label)
                                    .on_hover_text(word);
                                if i == 1
                                    && let Some(hits) = &mut self.probe
                                {
                                    hits[2] = Some(response.rect.center());
                                }
                                if response.clicked() {
                                    child = Some(Action::Trigger(
                                        target.node,
                                        target.row,
                                        Edit::Child(i),
                                    ));
                                }
                            }
                        });
                    });
            });
        if !open
            || response.is_some_and(|r| {
                r.response.clicked_elsewhere()
                    && !ctx.input(|i| {
                        i.pointer
                            .interact_pos()
                            .is_some_and(|p| target.anchor.contains(p))
                    })
            })
        {
            self.open = None;
        }
        child
    }
}

impl Canvas {
    /// 只在真正收到滚轮时对最前面的节点重新计算标签布局。这里使用当前帧的
    /// 相机与节点尺寸，避免快速撤销或缩放后拿上一帧的屏幕坐标命中错误词组。
    pub(super) fn trigger_wheel(
        &mut self,
        ui: &Ui,
        p: &Painter,
        nodes: &[V],
        layout: &Geometry,
        pos: Pos2,
        actions: &mut Vec<Action>,
    ) -> bool {
        let events: Vec<_> = ui.input(|i| {
            i.events
                .iter()
                .filter_map(|e| match e {
                    egui::Event::MouseWheel {
                        delta, modifiers, ..
                    } if delta.y != 0. && delta.y.abs() >= delta.x.abs() => {
                        Some((delta.y, *modifiers))
                    }
                    _ => None,
                })
                .collect()
        });
        if events.is_empty() {
            return self.triggers.wheel;
        }
        self.triggers.wheel = false;
        if self.zoom <= 0.4
            || self.drag.is_some()
            || events.iter().any(|(_, m)| m.command || m.ctrl || m.shift)
        {
            return false;
        }
        let Some(idx) = layout
            .rects
            .iter()
            .rposition(|&rect| self.rect(rect).contains(pos))
        else {
            return false;
        };
        let n = &nodes[idx];
        if extensions::lora_list(text(&n["type"])) && !collapsed(n) {
            self.triggers.wheel = self.scroll_loras(n, self.rect(layout.rects[idx]), pos, &events);
            if self.triggers.wheel {
                ui.ctx().request_repaint();
            }
            return self.triggers.wheel;
        }
        if n["type"] != extensions::TRIGGER || collapsed(n) {
            return false;
        }
        let z = self.zoom;
        let rect = self.rect(layout.rects[idx]);
        let area = trigger_area(n, rect, z);
        if !area.contains(pos) {
            return false;
        }
        let id = key(&n["id"]);
        let Some(flow) = Flow::new(
            p,
            n,
            area,
            z,
            self.triggers.scroll.get(&id).copied().unwrap_or(0.),
        ) else {
            return false;
        };
        if flow.weighted
            && let Some(chip) = flow.hit(pos)
            && !chip.edit.is_some_and(|r| r.contains(pos))
        {
            let value = step(ui.ctx());
            let steps = events
                .iter()
                .map(|(dy, _)| dy.signum() as f64 * value)
                .collect();
            actions.push(Action::Trigger(idx, chip.row, Edit::Wheel(steps)));
        } else if flow.limit > 0. {
            let distance: f32 = events.iter().map(|(dy, _)| dy.signum() * 30.).sum();
            self.triggers
                .scroll
                .insert(id, (flow.scroll - distance).clamp(0., flow.limit));
            ui.ctx().request_repaint();
        } else {
            return false;
        }
        self.triggers.wheel = true;
        true
    }
}

/// 隐藏消息只占序列化下标。端口区按两侧较高者计算，与画布可见控件行对齐。
pub(super) fn trigger_area(n: &V, rect: Rect, z: f32) -> Rect {
    let pins = list(&n["inputs"])
        .iter()
        .filter(|i| !i["widget"].is_object())
        .count()
        .max(list(&n["outputs"]).len());
    let fields = extensions::keys(n).unwrap_or_default();
    let rows = fields
        .iter()
        .take(list(&n["widgets_values"]).len())
        .filter(|k| !extensions::hidden(k))
        .count();
    Rect::from_min_max(
        rect.min + vec2(10., 39. + 22. * (pins + rows) as f32) * z,
        rect.max - Vec2::splat(10. * z),
    )
}

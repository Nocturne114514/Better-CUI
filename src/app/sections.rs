//! 参数侧栏按当前画布或选区列出节点。缓存里只放标题与控件下标，
//! 实际值每帧按原图读取。通过统一的 apply_widgets 提交，不复制整个选区。
pub(super) mod favorites;
use super::*;
use crate::controls::Specs;
use egui::Id;
use std::collections::HashSet;

#[derive(Default)]
pub(super) struct Sections {
    pub(super) all: bool,
    pub(super) favorites: bool,
    dragging: Option<usize>,
    favorite_edit: Option<Id>,
    owner: Option<Id>,
    expanded: HashSet<Id>,
    advanced: bool,
    searching: bool,
    cache: Option<Vec<Group>>,
    editing: Option<(usize, usize)>,
    pub(super) groups: usize,
}

struct Group {
    scope: Option<usize>,
    favorite: Option<usize>,
    idx: usize,
    id: Id,
    label: String,
    fields: Vec<String>,
    slots: Vec<usize>,
}

impl Sections {
    /// 任意节点的更改都可能影响别处的控件声明，例如 Primitive、提升参数或切换器。
    /// 保留用户展开的位置，编辑中的文本也必须在下一帧继续可见。
    pub(super) fn invalidate(&mut self) {
        self.cache = None;
    }
}

enum Action {
    Edit(usize, V, Vec<String>),
    Toggle(usize, String),
    Locate(usize),
    Details(usize),
}

/// 单节点和分组面板共用。必须在显示或搜索前检查隐藏规则，防止内部配置
/// 通过命中结果泄露出来。外层循环另行处理带有专用编辑器的结构化控件。
pub(super) fn hidden(
    n: &V,
    fields: &[String],
    k: &str,
    spec: &V,
    moss: Option<&crate::moss::View>,
) -> bool {
    spec[1]["hidden"] == true
        || extensions::hidden(k)
        || crate::filename::hidden(n, fields, k)
        || moss.is_some_and(|v| v.hidden(n, k))
}

/// 保留专用控件所需的额外行为。分组和单节点的字段名、候选和类型均由同一目录解析。
pub(super) fn editor(
    ui: &mut Ui,
    n: &V,
    i: usize,
    k: &str,
    spec: &V,
    value: &mut V,
    moss: Option<&crate::moss::View>,
) {
    if crate::director::known(n) && crate::director::derived(n, k) {
        ui.weak(format!("{} · 由时间线或素材决定", key(value)));
    } else if !moss.is_some_and(|v| crate::moss::editor(ui, v, i, value)) {
        edit_widget(ui, k, value, spec);
    }
}

/// 箭头直接用 CPU 折线绘制。部分中文界面字体没有小三角字符，
/// 搜索固定展开时改画蓝色竖线，避免暗示仍可单击折叠。
fn group_title(ui: &mut Ui, label: &str, open: bool, searching: bool) -> bool {
    let size = vec2((ui.available_width() - 1.).max(1.), 25.);
    let sense = if searching {
        egui::Sense::hover()
    } else {
        egui::Sense::click()
    };
    let (rect, response) = ui.allocate_exact_size(size, sense);
    if ui.is_rect_visible(rect) {
        let style = ui.style().interact(&response);
        let painter = ui.painter();
        let ink = style.fg_stroke.color;
        let center = rect.left_center() + vec2(10., 0.);
        painter.rect_filled(
            rect,
            4,
            if searching {
                C::from_rgb(30, 48, 68)
            } else {
                style.weak_bg_fill
            },
        );
        if searching {
            painter.line_segment([center - vec2(3., 6.), center + vec2(-3., 6.)], (2., BLUE));
        } else {
            let d = if open { vec2(0., 1.) } else { vec2(1., 0.) };
            let tip = center + d * 2.;
            let base = center - d * 2.;
            let side = vec2(-d.y, d.x) * 4.;
            painter.add(egui::Shape::line(
                vec![base - side, tip, base + side],
                (1.6, ink),
            ));
        }
        // 节点标题允许多行。侧栏只占一行，完整标题和编号留在悬停提示中。
        let short: String = label
            .lines()
            .next()
            .unwrap_or_default()
            .chars()
            .take(96)
            .collect();
        ui.painter_at(rect.shrink(2.)).text(
            rect.left_center() + vec2(20., 0.),
            egui::Align2::LEFT_CENTER,
            short,
            egui::FontId::proportional(14.),
            if searching {
                C::from_rgb(199, 229, 255)
            } else {
                ink
            },
        );
    }
    response.on_hover_text(label).clicked()
}

impl App {
    pub(crate) fn inspect_all(&mut self) {
        self.inspector = true;
        self.sections = Sections {
            all: true,
            ..Default::default()
        };
    }

    /// “全部”只指当前图定义。进入另一张图后，即使节点编号重复也不能复用旧行。
    /// 不在结果里摊平子图，避免同一份共享定义被多个实例重复改写。
    pub(super) fn parameter_sections(&mut self, ui: &mut Ui) -> bool {
        let count = list(&self.g()["nodes"]).len();
        let selected = self.canvas.selected.len();
        ui.horizontal_wrapped(|ui| {
            for (all, favorites, label) in [
                (false, false, format!("已选 {selected}")),
                (true, false, format!("全部节点 {count}")),
                (false, true, "收藏".to_owned()),
            ] {
                let active = self.sections.all == all && self.sections.favorites == favorites;
                if ui.selectable_label(active, label).clicked() && !active {
                    self.sections = Sections {
                        all,
                        favorites,
                        ..Default::default()
                    };
                }
            }
        });
        if self.sections.favorites {
            self.favorite_panel(ui);
            return true;
        }
        if !self.sections.all && selected < 2 {
            self.sections = Sections::default();
            return false;
        }
        if let Some(count) = &mut self.inspect_paints {
            *count += 1;
        }
        let mut state = std::mem::take(&mut self.sections);
        let owner = ui.make_persistent_id((
            "sections",
            self.sub,
            self.current_id(),
            state.all,
            (!state.all).then_some(&self.canvas.selected),
        ));
        let changed = state.owner != Some(owner);
        if changed {
            state = Sections {
                all: state.all,
                owner: Some(owner),
                ..Default::default()
            };
        }
        let reset = self.param_filter.header(ui, owner.with("search"), true);
        let pattern = self.param_filter.pattern();
        let searching = pattern.is_some();
        // Esc 由全局快捷键分发提前消费，仍须恢复未筛选的列表。
        if changed || reset || searching != state.searching {
            state.invalidate();
            state.editing = None;
        }
        state.searching = searching;
        ui.horizontal(|ui| {
            if ui.checkbox(&mut state.advanced, "高级").changed() {
                state.invalidate();
            }
            if !searching && ui.small_button("展开全部").clicked() {
                state.expanded = self
                    .section_indices(state.all)
                    .map(|idx| self.section_id(owner, self.sub, idx))
                    .collect();
            }
            if !searching && ui.small_button("全部折叠").clicked() {
                state.expanded.clear();
            }
        });
        if state.cache.is_none() {
            state.cache = Some(
                self.section_indices(state.all)
                    .filter_map(|idx| {
                        self.section_plan(self.sub, idx, owner, pattern.as_ref(), &state)
                    })
                    .collect(),
            );
        }
        let groups = state.cache.as_deref().unwrap_or_default();
        state.groups = groups.len();
        let mut action = None;
        let mut shown = 0;
        let mut editing = None;
        let mut area = egui::ScrollArea::vertical().id_salt(owner);
        if changed || reset {
            area = area.vertical_scroll_offset(0.);
        }
        area.show(ui, |ui| {
            if groups.is_empty() {
                ui.weak(if searching {
                    "没有匹配的节点或参数"
                } else {
                    "当前画布没有节点"
                });
            }
            for group in groups {
                let idx = group.idx;
                let open = searching || state.expanded.contains(&group.id);
                ui.push_id(group.id, |ui| {
                    ui.separator();
                    // 先按实际字体和内边距分配右侧按钮。固定预留宽度在部分 DPI
                    // 下少于按钮实际宽度，导致面板逐帧扩张并推动画布相机。
                    ui.allocate_ui_with_layout(
                        vec2(ui.available_width(), 25.),
                        Layout::right_to_left(Align::Center),
                        |ui| {
                            if ui
                                .small_button("详情")
                                .on_hover_text("只选此节点，打开完整属性和专用编辑器")
                                .clicked()
                            {
                                action = Some(Action::Details(idx));
                            }
                            if ui
                                .small_button("定位")
                                .on_hover_text("居中显示此节点，保留选区")
                                .clicked()
                            {
                                action = Some(Action::Locate(idx));
                            }
                            if group_title(ui, &group.label, open, searching) {
                                if open {
                                    state.expanded.remove(&group.id);
                                } else {
                                    state.expanded.insert(group.id);
                                }
                            }
                        },
                    );
                    if open {
                        if group.slots.is_empty() {
                            ui.weak("没有可见的普通参数，可查看详情");
                        } else {
                            shown += group.slots.len();
                            if let Some(next) = self.section_rows(ui, group, &mut editing) {
                                action = Some(next);
                            }
                        }
                    }
                });
            }
        });
        // 仅在持续输入时固定该行。修改了命中值并离开文本框后重算一次。
        if state.editing != editing && searching {
            state.invalidate();
        }
        state.editing = editing;
        self.param_filter.finish(shown, None);
        self.sections = state;
        match action {
            Some(Action::Toggle(idx, k)) => self.toggle_favorite(idx, &k),
            Some(Action::Locate(idx)) => {
                self.canvas.focus_node = Some(idx);
            }
            Some(Action::Details(idx)) => {
                self.sections = Default::default();
                self.param_filter = Default::default();
                self.focus_in_graph(idx);
            }
            Some(Action::Edit(idx, node, fields)) => {
                if let Err(err) = self.apply_widgets(idx, node, &fields) {
                    self.status = err.to_string();
                }
            }
            None => {}
        }
        true
    }

    fn section_indices(&self, all: bool) -> impl Iterator<Item = usize> + '_ {
        let count = list(&self.g()["nodes"]).len();
        let selected = &self.canvas.selected;
        (0..if all { count } else { selected.len() })
            .map(move |i| if all { i } else { selected[i] })
            .filter(move |&i| i < count)
    }

    fn section_id(&self, owner: Id, scope: Option<usize>, idx: usize) -> Id {
        let n = &graph(&self.doc, scope)["nodes"][idx];
        owner.with((idx, key(&n["id"]), text(&n["type"])))
    }

    /// 在文档、目录、选区、作用域或查询发生变化时重新建立索引。只枚举
    /// 已声明的普通表单，不把未知插件的原始 JSON 或连接的备用值当作可编辑项。
    fn section_plan(
        &self,
        scope: Option<usize>,
        idx: usize,
        owner: Id,
        query: Option<&params::Pattern>,
        state: &Sections,
    ) -> Option<Group> {
        let n = &graph(&self.doc, scope)["nodes"][idx];
        let defs = subgraphs(&self.doc);
        let class = text(&n["type"]);
        let inherited = crate::primitive::meta(graph(&self.doc, scope), n, &self.catalog);
        let meta = inherited
            .as_ref()
            .unwrap_or_else(|| crate::controls::editor_meta(n, &self.catalog));
        let title = instance_title(n, defs).unwrap_or_else(|| title(n, meta));
        let by_field = query.filter(|p| state.favorites || !p.matches(title));
        let fields = prompt::editor_names(defs, n, meta);
        let values = prompt::effective_values(n, meta, &fields);
        let specs = Specs::read(n, meta);
        let moss = crate::moss::View::read(n, meta);
        let board = class == crate::board::CLASS && crate::board::names(n).is_some();
        let mut slots = Vec::new();
        for (i, k) in fields.iter().enumerate() {
            if extensions::lora_list(class)
                || class == extensions::SHOW
                || class == extensions::TRIGGER && k == "toggle_trigger_words"
                || class == "LoadImage" && i == 1 && values[i] == "image"
                || board && crate::board::internal(k)
                || crate::board::draw::requested(n) && crate::board::draw::inactive_field(k)
                || crate::impact::weilin(n) && crate::impact::hidden(n, k)
                || crate::director::known(n) && crate::director::internal(k)
                || i == 0 && crate::video_edit::field(n).is_some()
                || crate::boxes::known(n) && matches!(k.as_str(), "editor_state" | "last_incoming")
                || list(&n["inputs"])
                    .iter()
                    .any(|p| !p["link"].is_null() && (p["widget"]["name"] == *k || p["name"] == *k))
            {
                continue;
            }
            let val = if values.is_object() {
                &values[k]
            } else {
                &values[i]
            };
            let binding = crate::subgraph::bindings::resolve(defs, n, k, &self.catalog);
            if !(val.is_number()
                || val.is_boolean()
                || val.is_string()
                || binding.is_some() && structured::supported(val))
            {
                continue;
            }
            let spec = binding.as_ref().map_or_else(|| specs.get(i, k), |b| b.spec);
            if hidden(n, &fields, k, spec, moss.as_ref())
                || !state.advanced && spec[1]["advanced"] == true
            {
                continue;
            }
            let label = binding.as_ref().map_or("", |b| b.label);
            if by_field.is_some_and(|q| {
                !q.field(k, label, spec, val)
                    && !binding
                        .as_ref()
                        .is_some_and(|b| q.field(b.field, label, spec, val))
            }) && state.editing != Some((idx, i))
            {
                continue;
            }
            slots.push(i);
        }
        if by_field.is_some() && slots.is_empty() {
            return None;
        }
        Some(Group {
            scope,
            favorite: None,
            idx,
            id: self.section_id(owner, scope, idx),
            label: format!("#{}  {title}", key(&n["id"])),
            fields,
            slots,
        })
    }

    /// 只有值实际变化时才生成一个节点副本。每个参数按图、节点、原始字段位置
    /// 和名称隔离 egui 状态，折叠邻居和筛选都不会让焦点跳到同名控件上。
    fn section_rows(
        &self,
        ui: &mut Ui,
        group: &Group,
        editing: &mut Option<(usize, usize)>,
    ) -> Option<Action> {
        let idx = group.idx;
        let scope = group.scope;
        let n = &graph(&self.doc, scope)["nodes"][idx];
        let fields = &group.fields;
        let inherited = crate::primitive::meta(graph(&self.doc, scope), n, &self.catalog);
        let meta = inherited
            .as_ref()
            .unwrap_or_else(|| crate::controls::editor_meta(n, &self.catalog));
        let specs = Specs::read(n, meta);
        let moss = crate::moss::View::read(n, meta);
        let original = prompt::effective_values(n, meta, fields);
        if let Some((message, warn)) = crate::h3::hint(n, fields, &original)
            .or_else(|| crate::loop_video::hint(n, fields, &original))
        {
            ui.colored_label(if warn { C::LIGHT_YELLOW } else { BLUE }, message);
        }
        let mut changed = None;
        for &i in &group.slots {
            let k = &fields[i];
            let binding =
                crate::subgraph::bindings::resolve(subgraphs(&self.doc), n, k, &self.catalog);
            let (name, spec) = binding
                .as_ref()
                .map_or_else(|| (k.as_str(), specs.get(i, k)), |b| (b.field, b.spec));
            let label = binding
                .as_ref()
                .map(|b| b.label)
                .filter(|s| !s.is_empty())
                .unwrap_or(k);
            let value = if original.is_object() {
                &original[k]
            } else {
                &original[i]
            };
            let mut next = value.clone();
            ui.push_id((i, k), |ui| {
                if group.favorite.is_some() {
                    ui.small(label).on_hover_text(format!("{k} · {name}"));
                } else if favorites::label(
                    ui,
                    &self.doc,
                    scope,
                    idx,
                    k,
                    label,
                    &format!("{k} · {name}"),
                ) {
                    changed = Some(Action::Toggle(idx, k.clone()));
                }
                if binding.is_some() && structured::supported(&next) {
                    structured::editor(ui, name, spec, &mut next);
                } else {
                    editor(ui, n, i, name, spec, &mut next, moss.as_ref());
                }
                if params::editing(ui, name) {
                    *editing = Some((idx, i));
                }
                kj_hint(ui, text(&n["type"]), k, &next);
            });
            if next != *value {
                let mut draft = n.clone();
                draft["widgets_values"] = original.as_ref().clone();
                if original.is_object() {
                    draft["widgets_values"][k] = next;
                } else {
                    draft["widgets_values"][i] = next;
                }
                changed = Some(Action::Edit(idx, draft, fields.clone()));
            }
        }
        changed
    }
}

#[cfg(test)]
mod tests;

//! 全局参数收藏保存在根工作流的 extra 中。图定义的 UUID 与节点 ID
//! 一起定位源控件，实例路径只用于执行，绝不能用作收藏的定位依据。
use super::*;
use std::collections::HashMap;

fn entries(doc: &V) -> &[V] {
    list(&doc["extra"]["favoritedWidgets"]["favorites"])
}

/// 原版仅在节点 ID 含冒号时启用扩展格式。对 UTF-8 字节执行
/// encodeURIComponent 等价转义，避免把节点名中的冒号认作分隔符。
fn locator(scope: Option<&str>, node: &V) -> Option<String> {
    if !(node.is_string() || node.is_i64() || node.is_u64()) {
        return None;
    }
    let id = key(node);
    if id.is_empty() {
        return None;
    }
    if let Some(def) = scope
        && (def.len() != 36 || uuid::Uuid::parse_str(def).is_err())
    {
        return None;
    }
    if !id.contains(':') {
        return Some(match scope {
            None => id,
            Some(def) => format!("{def}:{id}"),
        });
    }
    use std::fmt::Write as _;
    let mut out = scope.map_or_else(|| "~root:".to_owned(), |def| format!("~subgraph:{def}:"));
    for b in id.bytes() {
        if b.is_ascii_alphanumeric() || b"-_.!~*'()".contains(&b) {
            out.push(b as char);
        } else {
            write!(&mut out, "%{b:02X}").ok()?;
        }
    }
    Some(out)
}

fn address(doc: &V, scope: Option<usize>, idx: usize) -> Option<String> {
    let g = graph(doc, scope);
    locator(scope.map(|_| text(&g["id"])), &g["nodes"][idx]["id"])
}

/// 旧版 nodeId 在根图中解析。只在实际操作那一项时改动原数组，
/// 忽略暂时缺少插件或节点的条目，保留未来版本写入的附加字段。
fn saved_address(item: &V) -> Option<std::borrow::Cow<'_, str>> {
    if let Some(id) = item["nodeLocatorId"].as_str().filter(|s| !s.is_empty()) {
        Some(id.into())
    } else if item["nodeLocatorId"].is_null() || item["nodeLocatorId"] == "" {
        locator(None, &item["nodeId"]).map(Into::into)
    } else {
        None
    }
}

fn matches(item: &V, id: &str, k: &str) -> bool {
    item["widgetName"] == k && saved_address(item).as_deref() == Some(id)
}

/// 手绘星形，不依赖系统字体是否有星标字形。标签始终截断到侧栏剩余宽度。
pub(in crate::app) fn label(
    ui: &mut Ui,
    doc: &V,
    scope: Option<usize>,
    idx: usize,
    k: &str,
    label: &str,
    hint: &str,
) -> bool {
    let mut clicked = false;
    ui.horizontal(|ui| {
        if let Some(id) = address(doc, scope, idx) {
            let active = entries(doc).iter().any(|v| matches(v, &id, k));
            let (rect, response) = ui.allocate_exact_size(vec2(16., 16.), egui::Sense::click());
            if ui.is_rect_visible(rect) {
                let color = if active {
                    C::from_rgb(255, 196, 73)
                } else if response.hovered() {
                    BLUE
                } else {
                    ui.visuals().weak_text_color()
                };
                let points = (0..10)
                    .map(|i| {
                        let angle = (i as f32 * 0.2 - 0.5) * std::f32::consts::PI;
                        rect.center()
                            + vec2(angle.cos(), angle.sin()) * if i % 2 == 0 { 7. } else { 3.4 }
                    })
                    .collect();
                ui.painter().add(egui::Shape::closed_line(
                    points,
                    (if active { 2. } else { 1.2 }, color),
                ));
            }
            clicked = response
                .on_hover_text(if active {
                    "取消收藏"
                } else {
                    "收藏参数"
                })
                .clicked();
        }
        ui.add(egui::Label::new(RichText::new(label).small()).truncate())
            .on_hover_text(hint);
    });
    clicked
}

enum Change {
    Append(V),
    Remove(usize),
    Move(usize, usize),
}

impl App {
    pub(crate) fn inspect_favorites(&mut self) {
        self.inspector = true;
        self.sections = Sections {
            favorites: true,
            ..Default::default()
        };
    }

    pub(in crate::app) fn toggle_favorite(&mut self, idx: usize, k: &str) {
        let Some(id) = address(&self.doc, self.sub, idx) else {
            return;
        };
        let change = if let Some(pos) = entries(&self.doc).iter().position(|v| matches(v, &id, k)) {
            Change::Remove(pos)
        } else {
            Change::Append(json!({"nodeLocatorId":id,"widgetName":k}))
        };
        if let Err(err) = self.change_favorite(change) {
            self.status = err.to_string();
        }
    }

    /// 先验证元数据容器，再创建撤销点。无效结构可能属于其他扩展，
    /// 不能用空数组覆盖。拖放下标指向原数组，避免删除隐藏或失效条目。
    fn change_favorite(&mut self, change: Change) -> Result<()> {
        let extra = &self.doc["extra"];
        let meta = &extra["favoritedWidgets"];
        let old = &meta["favorites"];
        ensure!(
            (extra.is_null() || extra.is_object())
                && (meta.is_null() || meta.is_object())
                && (old.is_null() || old.is_array()),
            "收藏数据格式异常，已保留原始内容"
        );
        let mut rows = list(old).to_vec();
        match change {
            Change::Append(v) => rows.push(v),
            Change::Remove(i) if i < rows.len() => {
                rows.remove(i);
            }
            Change::Move(i, j) if i < rows.len() && j < rows.len() && i != j => {
                let item = rows.remove(i);
                rows.insert(j, item);
            }
            _ => return Ok(()),
        }
        self.checkpoint();
        self.doc["extra"]["favoritedWidgets"]["favorites"] = V::Array(rows);
        self.sections.favorite_edit = None;
        Ok(())
    }

    /// 从文档中的已知节点构造定位表，避免按不可信字符串路径下标访问。
    /// 重复地址视为歧义，不能让编辑落到第一个碰巧同号的节点。
    fn favorite_groups(
        &self,
        owner: Id,
        pattern: Option<&params::Pattern>,
        state: &Sections,
    ) -> Vec<Group> {
        let rows = entries(&self.doc);
        if rows.is_empty() {
            return Vec::new();
        }
        let mut index = HashMap::new();
        for scope in std::iter::once(None).chain((0..subgraphs(&self.doc).len()).map(Some)) {
            for idx in 0..list(&graph(&self.doc, scope)["nodes"]).len() {
                if let Some(id) = address(&self.doc, scope, idx) {
                    index
                        .entry(id)
                        .and_modify(|v| *v = None)
                        .or_insert(Some((scope, idx)));
                }
            }
        }
        rows.iter()
            .enumerate()
            .filter_map(|(pos, row)| {
                let address = saved_address(row)?;
                let (scope, idx) = (*index.get(address.as_ref())?)?;
                let k = row["widgetName"].as_str()?;
                let id = owner.with((pos, address.as_ref(), k));
                let query = pattern.filter(|_| state.favorite_edit != Some(id));
                let mut group = self.section_plan(scope, idx, id, query, state)?;
                group.slots.retain(|&slot| group.fields[slot] == k);
                if group.slots.len() != 1 {
                    return None;
                }
                group.favorite = Some(pos);
                group.id = id;
                if scope.is_some() {
                    let name = text(&graph(&self.doc, scope)["name"]);
                    group.label = format!(
                        "{} · {}",
                        if name.is_empty() { "子图" } else { name },
                        group.label
                    );
                }
                Some(group)
            })
            .collect()
    }

    pub(super) fn favorite_panel(&mut self, ui: &mut Ui) {
        if let Some(count) = &mut self.inspect_paints {
            *count += 1;
        }
        let mut state = std::mem::take(&mut self.sections);
        let owner = ui.make_persistent_id("workflow-favorites");
        let reset = self.param_filter.header(ui, owner.with("search"), true);
        let pattern = self.param_filter.pattern();
        let searching = pattern.is_some();
        if reset || searching != state.searching {
            state.invalidate();
            state.favorite_edit = None;
            state.dragging = None;
        }
        state.searching = searching;
        state.advanced = true;
        let mut area = egui::ScrollArea::vertical().id_salt(owner);
        if reset || state.owner != Some(owner) {
            area = area.vertical_scroll_offset(0.);
        }
        state.owner = Some(owner);
        if state.cache.is_none() {
            state.cache = Some(self.favorite_groups(owner, pattern.as_ref(), &state));
        }
        let groups = state.cache.as_deref().unwrap_or_default();
        state.groups = groups.len();
        let mut action = None;
        let mut locate = None;
        let mut change = None;
        let mut editing = None;
        let mut target = None;
        let pointer = ui.input(|i| i.pointer.interact_pos());
        area.show(ui, |ui| {
            if groups.is_empty() {
                ui.weak(if searching {
                    "没有匹配的收藏参数"
                } else if entries(&self.doc).is_empty() {
                    "在参数名旁点星标，常用参数就会出现在这里。"
                } else {
                    "收藏的参数暂不可用，原记录已保留。"
                });
            }
            for group in groups {
                let pos = group.favorite.unwrap();
                let row = ui
                    .push_id(group.id, |ui| {
                        ui.separator();
                        ui.allocate_ui_with_layout(
                            vec2(ui.available_width(), 25.),
                            Layout::right_to_left(Align::Center),
                            |ui| {
                                if ui
                                    .small_button("移除")
                                    .on_hover_text("仅取消收藏，保留参数值")
                                    .clicked()
                                {
                                    change = Some(Change::Remove(pos));
                                }
                                if ui
                                    .small_button("定位")
                                    .on_hover_text("进入对应画布并居中显示节点")
                                    .clicked()
                                {
                                    locate = Some((group.scope, group.idx));
                                }
                                let sense = if searching {
                                    egui::Sense::hover()
                                } else {
                                    egui::Sense::drag()
                                };
                                // 给拖动分配独立命中区。Label 可能启用选字，标题
                                // 很长时其文本中心还可能落在可视范围以外。
                                let (rect, title) = ui.allocate_exact_size(
                                    vec2((ui.available_width() - 1.).max(1.), 24.),
                                    sense,
                                );
                                let painter = ui.painter_at(rect);
                                if !searching {
                                    for dy in [-4., 0., 4.] {
                                        painter.hline(
                                            rect.left() + 2. ..=rect.left() + 12.,
                                            rect.center().y + dy,
                                            (1.4, ui.visuals().weak_text_color()),
                                        );
                                    }
                                    if title.drag_started() || title.is_pointer_button_down_on() {
                                        state.dragging = Some(pos);
                                    }
                                }
                                let offset = if searching { 0. } else { 18. };
                                painter.text(
                                    rect.left_center() + vec2(offset, 0.),
                                    egui::Align2::LEFT_CENTER,
                                    group
                                        .label
                                        .lines()
                                        .next()
                                        .unwrap_or_default()
                                        .chars()
                                        .take(96)
                                        .collect::<String>(),
                                    egui::FontId::proportional(14.),
                                    BLUE,
                                );
                                let detail = if group.scope.is_some() {
                                    "编辑会影响引用此定义的实例"
                                } else {
                                    "根画布"
                                };
                                let title = if searching {
                                    title
                                } else {
                                    title.on_hover_cursor(egui::CursorIcon::Grab)
                                };
                                title.on_hover_text(format!(
                                    "{} · {detail}{}",
                                    group.label,
                                    if searching {
                                        ""
                                    } else {
                                        "\n拖动标题调整顺序"
                                    }
                                ));
                            },
                        );
                        let mut focus = None;
                        if let Some(edit) = self.section_rows(ui, group, &mut focus) {
                            action = Some((group.scope, edit));
                        }
                        if focus.is_some() {
                            editing = Some(group.id);
                        }
                    })
                    .response
                    .rect;
                if let Some(source) = state.dragging
                    && source != pos
                    && pointer.is_some_and(|p| row.contains(p) && ui.clip_rect().contains(p))
                {
                    target = Some(pos);
                    let y = if source < pos {
                        row.bottom()
                    } else {
                        row.top()
                    };
                    ui.painter().hline(row.x_range(), y, (2., BLUE));
                }
            }
        });
        if !ui.input(|i| i.pointer.primary_down())
            && let Some(source) = state.dragging.take()
            && ui.input(|i| i.pointer.primary_released())
            && let Some(dest) = target
        {
            change = Some(Change::Move(source, dest));
        }
        if searching && state.favorite_edit != editing {
            state.invalidate();
        }
        state.favorite_edit = editing;
        self.param_filter.finish(state.groups, None);
        self.sections = state;
        if let Some((scope, Action::Edit(idx, node, fields))) = action
            && let Err(err) = self.apply_widgets_at(scope, idx, node, &fields)
        {
            self.status = err.to_string();
            return;
        }
        if let Some(change) = change
            && let Err(err) = self.change_favorite(change)
        {
            self.status = err.to_string();
        }
        if let Some((scope, idx)) = locate {
            if self.sub != scope {
                self.navigate(scope);
            }
            self.focus_in_graph(idx);
        }
    }
}

#[cfg(test)]
mod tests;

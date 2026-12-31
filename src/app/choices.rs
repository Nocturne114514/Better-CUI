//! 画布单选框。搜索词和光标只属于这一次展开，取消不能修改工作流。
//! 列表借用当前目录，滚动只绘制可见行，不为每个模型建立纹理或控件。
use super::*;

#[derive(Default)]
pub(super) struct List {
    query: String,
    cursor: usize,
    pub opened: bool,
}

impl List {
    /// 选中项保留原始类型。按键移动的是候选光标，只有回车和单击才提交。
    pub fn show(&mut self, ui: &mut Ui, field: &str, spec: &V, value: &mut V) -> bool {
        let opts = crate::controls::options(field, spec);
        let current = crate::controls::position(opts, spec, value);
        let first = !self.opened;
        self.opened = true;
        if first {
            self.cursor = current.unwrap_or(0);
        }
        let title = key(value);
        ui.add(egui::Label::new(RichText::new(&title).strong()).truncate())
            .on_hover_text(&title);
        if current.is_none() {
            ui.colored_label(C::LIGHT_YELLOW, "当前选项不可用，已保留原值。");
        }
        let mut changed = false;
        if opts.len() > 24 {
            let response = ui.add(
                egui::TextEdit::singleline(&mut self.query)
                    .hint_text("搜索选项…")
                    .desired_width(f32::INFINITY),
            );
            if first {
                response.request_focus();
            }
            changed = response.changed();
        }
        // 回车可能同时用于输入法上屏，组合文字期间不接管按键。
        let key_pressed = |k| {
            ui.input(|i| {
                i.modifiers.is_none()
                    && i.key_pressed(k)
                    && !i.events.iter().any(|e| matches!(e, egui::Event::Ime(_)))
            })
        };
        let down = key_pressed(Key::ArrowDown);
        let up = key_pressed(Key::ArrowUp);
        let enter = key_pressed(Key::Enter);
        let needle = self.query.trim().to_lowercase();
        let hits = (!needle.is_empty()).then(|| {
            opts.iter()
                .enumerate()
                .filter_map(|(i, v)| {
                    let v = crate::dynamic::choice(spec, v);
                    v.as_str()
                        .map_or_else(|| v.to_string(), str::to_lowercase)
                        .contains(&needle)
                        .then_some(i)
                })
                .collect::<Vec<_>>()
        });
        let count = hits.as_ref().map_or(opts.len(), Vec::len);
        if changed {
            self.cursor = 0;
        }
        if count == 0 {
            ui.weak("没有匹配项");
            return false;
        }
        self.cursor = self
            .cursor
            .saturating_add(usize::from(down))
            .saturating_sub(usize::from(up))
            .min(count - 1);
        let at = |i: usize| hits.as_ref().map_or(i, |h| h[i]);
        let mut picked = enter.then(|| at(self.cursor));
        let height = ui.spacing().interact_size.y;
        let mut scroll = egui::ScrollArea::vertical()
            .max_height(235.)
            .id_salt("choices");
        // 仅在定位或导航时跟随光标，避免覆盖鼠标滚轮产生的滚动偏移。
        if first || changed || down || up {
            scroll = scroll.vertical_scroll_offset(
                self.cursor.saturating_sub(4) as f32 * (height + ui.spacing().item_spacing.y),
            );
        }
        ui.scope(|ui| {
            ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Truncate);
            scroll.show_rows(ui, height, count, |ui, rows| {
                for row in rows {
                    let index = at(row);
                    let label = key(crate::dynamic::choice(spec, &opts[index]));
                    let text = if current == Some(index) {
                        RichText::new(&label).color(C::LIGHT_BLUE)
                    } else {
                        RichText::new(&label)
                    };
                    if ui
                        .add_sized(
                            [ui.available_width(), height],
                            Button::selectable(self.cursor == row, text),
                        )
                        .on_hover_text(&label)
                        .clicked()
                    {
                        picked = Some(index);
                    }
                }
            });
        });
        if let Some(i) = picked {
            *value = crate::dynamic::choice(spec, &opts[i]).clone();
            return true;
        }
        false
    }
}

impl App {
    /// 重新解析接线和动态分支，撤销边界与属性面板相同。切换失败不写入历史。
    pub(super) fn step_choice(&mut self, i: usize, j: usize, side: i32) -> Result<()> {
        let n = &self.g()["nodes"][i];
        let inherited = crate::primitive::meta(self.g(), n, &self.catalog);
        let meta = inherited
            .as_ref()
            .unwrap_or_else(|| crate::controls::editor_meta(n, &self.catalog));
        let fields = prompt::editor_names(subgraphs(&self.doc), n, meta);
        let (_, choice, next) = crate::controls::choices(
            n,
            meta,
            subgraphs(&self.doc),
            &self.catalog,
            &fields,
            Some((j, side)),
        )
        .pop()
        .context("选项或接线已变化，请重新选择")?;
        let Some(next) = next else {
            if choice.index.is_none() {
                self.status = "当前选项不可用，请点中间从列表选择".into();
            }
            return Ok(());
        };
        let mut edited = n.clone();
        let mut values = prompt::effective_values(n, meta, &fields).into_owned();
        if values.is_object() {
            values[&fields[j]] = next;
        } else {
            values[j] = next;
        }
        edited["widgets_values"] = values;
        self.widget = None;
        self.apply_widgets(i, edited, &fields)
    }
}

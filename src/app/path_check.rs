//! 文件菜单中的模型路径检查。窗口持有草稿，不排队、不下载权重。
//! 目录或文档变化时销毁草稿，确认时再按最新目录做整组校验。
use super::*;
use crate::models::paths::{Report, State};

struct Draft {
    next: Option<String>,
    checked: bool,
}

pub(super) struct Dialog {
    tab: u64,
    report: Report,
    draft: Vec<Draft>,
    editing: Option<(usize, choices::List)>,
    error: String,
    frames: usize,
}

fn path_label(ui: &mut Ui, s: &str, color: C) {
    ui.add(egui::Label::new(RichText::new(s).color(color)).truncate())
        .on_hover_text(s);
}

impl Dialog {
    fn selected(&self) -> Vec<(usize, String)> {
        self.draft
            .iter()
            .enumerate()
            .filter(|(_, d)| d.checked)
            .filter_map(|(i, d)| Some((i, d.next.clone()?)))
            .collect()
    }

    /// 复用节点本身的选项搜索。仅写入本次草稿，返回列表后仍需显式确认。
    fn choose(&mut self, ui: &mut Ui, cat: &V) {
        let Some((i, selector)) = &mut self.editing else {
            return;
        };
        let row = &self.report.rows[*i];
        ui.heading("选择替换文件");
        path_label(ui, &format!("{} · {}", row.class, row.field), BLUE);
        let mut value = json!(row.old);
        if selector.show(ui, &row.field, row.spec(cat), &mut value) {
            self.draft[*i] = Draft {
                next: value.as_str().map(str::to_owned),
                checked: true,
            };
            self.editing = None;
        }
        if ui.button("返回检查列表").clicked() {
            self.editing = None;
        }
    }
}

impl App {
    pub(crate) fn check_model_paths(&mut self, probe: bool) -> Result<()> {
        ensure!(self.catalog.is_object(), "请先连接后端或打开离线节点目录");
        self.expect_paths = probe;
        let report = Report::scan(&self.doc, &self.catalog);
        let draft = report
            .rows
            .iter()
            .map(|r| Draft {
                next: r.suggested.clone(),
                checked: false,
            })
            .collect();
        self.path_check = Some(Dialog {
            tab: self.tabs.id(),
            report,
            draft,
            editing: None,
            error: String::new(),
            frames: 0,
        });
        Ok(())
    }

    pub(super) fn verify_model_paths(&self) -> Result<()> {
        if self.expect_paths {
            let d = self.path_check.as_ref().context("模型路径检查已关闭")?;
            ensure!(
                d.frames > 0 && d.tab == self.tabs.id() && d.selected().is_empty(),
                "模型检查未绘制或意外选中替换项"
            );
            println!(
                "model_paths matched={} review={} connected={} skipped={} frames={} submitted=0",
                d.report.matched,
                d.report.rows.len(),
                d.report.connected,
                d.report.skipped,
                d.frames
            );
        }
        Ok(())
    }

    fn apply_paths(&mut self, d: &Dialog) -> Result<()> {
        ensure!(
            d.tab == self.tabs.id() && !self.busy,
            "请等待当前请求完成并重新检查"
        );
        let choices = d.selected();
        let next = d.report.changed(&self.doc, &self.catalog, &choices)?;
        self.checkpoint();
        self.doc = next;
        self.status = format!("已替换 {} 处模型路径 · Ctrl+Z 一次撤销", choices.len());
        Ok(())
    }

    pub(super) fn path_window(&mut self, ctx: &egui::Context) {
        let Some(mut d) = self.path_check.take() else {
            return;
        };
        if d.tab != self.tabs.id() {
            return;
        }
        let (mut close, mut apply, mut focus) = (false, false, None);
        let modal = egui::Modal::new(egui::Id::unique("model-path-check")).show(ctx, |ui| {
            d.frames += 1;
            ui.set_width((ctx.content_rect().width() - 54.).clamp(286., 680.));
            // 默认弹层高度会截短最后一行。先按窗口给出可用空间，再由列表
            // 根据内容收缩，短工作流不会留下空白区域。
            ui.set_max_height((ctx.content_rect().height() - 54.).max(260.));
            if d.editing.is_some() {
                d.choose(ui, &self.catalog);
                return;
            }
            ui.horizontal(|ui| {
                ui.heading("检查模型路径");
                ui.weak(if self.reconnect.is_some() {
                    "离线目录"
                } else {
                    "当前节点目录"
                });
            });
            let r = &d.report;
            ui.label(format!(
                "{} 项待核对    {} 项匹配    {} 项已接线    {} 项跳过",
                r.rows.len(),
                r.matched,
                r.connected,
                r.skipped
            ));
            ui.weak("按加载器的可选文件核对。含禁用、旁路和共享定义，跳过 Manager 列表。");
            ui.separator();
            if r.rows.is_empty() {
                ui.label("已核对的路径没有差异。未检查文件内容或模型权重。");
            }
            // 虚拟列表每行包含标题、两条路径和分隔线。行高与字体设置一起增长。
            let height = (ui.text_style_height(&egui::TextStyle::Body) * 3. + 26.).max(80.);
            egui::ScrollArea::vertical()
                .max_height((ctx.content_rect().height() - 245.).clamp(height, 520.))
                .show_rows(ui, height, r.rows.len(), |ui, rows| {
                    for i in rows {
                        let row = &r.rows[i];
                        let draft = &mut d.draft[i];
                        ui.push_id(i, |ui| {
                            let at = row
                                .scope
                                .map_or_else(|| "主图".into(), |j| format!("共享定义 {}", j + 1));
                            let state = match row.mode {
                                2 => " · 禁用",
                                4 => " · 旁路",
                                _ => "",
                            };
                            let role = if row.promoted { " · 提升控件" } else { "" };
                            let title = format!(
                                "{at}  #{}  {} · {}{role}{state}",
                                key(&row.id),
                                row.class,
                                row.field
                            );
                            let detail = format!("{title}\n保存字段 · {}", row.key);
                            ui.horizontal(|ui| {
                                ui.add_enabled(
                                    draft.next.is_some(),
                                    egui::Checkbox::without_text(&mut draft.checked),
                                )
                                .on_hover_text("勾选后才会替换");
                                if ui
                                    .small_button("定位")
                                    .on_hover_text("关闭检查并定位控件所在节点，放弃未应用的更改")
                                    .clicked()
                                {
                                    focus = Some(i);
                                }
                                if ui
                                    .add_enabled(row.state.editable(), Button::new("选择…").small())
                                    .clicked()
                                {
                                    d.editing = Some((i, choices::List::default()));
                                }
                                ui.colored_label(
                                    if row.state == State::Separator {
                                        C::LIGHT_BLUE
                                    } else {
                                        C::LIGHT_YELLOW
                                    },
                                    row.state.label(),
                                );
                                ui.add(egui::Label::new(title).truncate())
                                    .on_hover_text(detail);
                            });
                            ui.indent("files", |ui| {
                                path_label(ui, &format!("原值    {}", row.old), C::from_gray(201));
                                if let Some(target) = &draft.next {
                                    path_label(
                                        ui,
                                        &format!("替换    {target}"),
                                        if draft.checked { C::LIGHT_GREEN } else { BLUE },
                                    );
                                } else {
                                    ui.weak(match row.state {
                                        State::Conflict => "请核对控件顺序和具名值",
                                        State::Empty => "请检查插件或刷新节点目录",
                                        _ => "请手动选择文件",
                                    });
                                }
                            });
                            ui.separator();
                        });
                    }
                });
            ui.separator();
            ui.weak("同名文件可能是不同权重。修改共享定义会影响所有实例。");
            if !d.error.is_empty() {
                ui.colored_label(C::LIGHT_RED, &d.error);
            }
            ui.horizontal_wrapped(|ui| {
                if ui
                    .button("勾选分隔符差异")
                    .on_hover_text("只勾选路径分隔符不同、其余字符完全相同的建议")
                    .clicked()
                {
                    for (row, draft) in r.rows.iter().zip(&mut d.draft) {
                        if row.state == State::Separator && row.suggested == draft.next {
                            draft.checked = true;
                        }
                    }
                }
                if ui.button("取消勾选").clicked() {
                    for draft in &mut d.draft {
                        draft.checked = false;
                    }
                }
                close = ui.button("关闭").clicked();
                let count = d.draft.iter().filter(|x| x.checked).count();
                apply = ui
                    .add_enabled(
                        !self.busy && count > 0,
                        Button::new(format!("应用 {count} 项")),
                    )
                    .clicked();
            });
        });
        if close || modal.should_close() {
            return;
        }
        if let Some(i) = focus {
            let row = &d.report.rows[i];
            if self.sub != row.scope {
                self.navigate(row.scope);
            }
            self.focus_in_graph(row.node);
            self.inspector = true;
            return;
        }
        if apply {
            match self.apply_paths(&d) {
                Ok(()) => return,
                Err(e) => d.error = e.to_string(),
            }
        }
        self.path_check = Some(d);
    }
}

#[cfg(test)]
#[path = "path_check_tests.rs"]
mod tests;

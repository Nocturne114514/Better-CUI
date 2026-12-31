//! 输出端口选择器。只有显式确认才改图，并把多条预览链组合成一次撤销。
//! “接上并运行”只提交新预览的上游，沿用当前批次、种子和子图路径规则。
use super::partial::{append_preview, preview_chain};
use super::*;

struct Row {
    source: (usize, usize),
    label: String,
    detail: String,
    terms: String,
    chosen: bool,
    missing: Option<&'static str>,
}

pub(super) struct Dialog {
    tab: u64,
    sub: Option<usize>,
    prefix: Option<String>,
    rows: Vec<Row>,
    query: String,
    no_output: bool,
    front: bool,
    error: String,
}

impl App {
    /// CLI 与界面共用选择器，启动此视图不执行、不编辑、不写入工作流。
    pub(crate) fn preview_ports(&mut self) {
        let empty = !self.report().has_output;
        self.choose_previews(empty);
    }

    pub(super) fn verify_preview_choices(&self) -> Result<()> {
        if let Some(d) = &self.preview_choices {
            println!(
                "preview_ports candidates={} checked={} no_output={}",
                d.rows.len(),
                d.rows.iter().filter(|r| r.chosen).count(),
                d.no_output
            );
            ensure!(d.error.is_empty(), "预览端口选择器出错");
        }
        Ok(())
    }

    /// 只列可执行的来源。子图实例是画布上的有效输出来源，模式开关按
    /// 当前完整实例路径解析。没有实例路径时仅允许编辑共享定义。
    pub(super) fn choose_previews(&mut self, no_output: bool) {
        let mut rows = Vec::new();
        let switches = crate::switches::Plan::read(&self.doc).unwrap_or_default();
        let defs = subgraphs(&self.doc);
        for (i, n) in list(&self.g()["nodes"]).iter().enumerate() {
            let class = text(&n["type"]);
            let meta = &self.catalog[class];
            let mode = self.canvas.output_key(n).map_or_else(
                || switches.reported(self.sub, i, n),
                |id| switches.mode(n, || id),
            );
            let definition = defs.iter().find(|d| d["id"] == class);
            if !prompt::included(class, &self.catalog, mode)
                || (!meta.is_object() && definition.is_none())
            {
                continue;
            }
            let node_name = definition
                .and_then(|d| d["name"].as_str())
                .filter(|_| n["title"].is_null())
                .unwrap_or_else(|| title(n, meta));
            for (j, p) in list(&n["outputs"]).iter().enumerate() {
                let Some(kind) = p["type"].as_str() else {
                    continue;
                };
                let name = p["label"]
                    .as_str()
                    .filter(|s| !s.is_empty())
                    .or_else(|| p["name"].as_str())
                    .unwrap_or(kind);
                let label = format!("#{}  {}  ·  {}", key(&n["id"]), node_name, name);
                let chain = preview_chain(kind, &self.catalog);
                let missing = chain
                    .iter()
                    .find(|(c, _)| !self.catalog[*c].is_object())
                    .map(|&(c, _)| c);
                let end = chain.last().unwrap().0;
                let preview = class_title(end, &self.catalog[end]);
                let detail = if kind == "VIDEO" && end == crate::video_edit::TRIM {
                    format!("端口 {}    VIDEO   →   完整视频预览 · VideoTrim", j + 1)
                } else if kind == "VIDEO" {
                    format!(
                        "端口 {}    VIDEO   →   仅文字 · 当前后端无可用 VideoTrim",
                        j + 1
                    )
                } else {
                    format!("端口 {}    {kind}   →   {preview}", j + 1)
                };
                let terms =
                    format!("{label} {detail} {class} {end} {}", text(&p["name"])).to_lowercase();
                rows.push(Row {
                    source: (i, j),
                    label,
                    detail,
                    terms,
                    missing,
                    chosen: missing.is_none() && self.canvas.selected.contains(&i) && j == 0,
                });
            }
        }
        self.preview_choices = Some(Dialog {
            tab: self.tabs.id(),
            sub: self.sub,
            prefix: self.canvas.prefix.clone(),
            rows,
            query: String::new(),
            no_output,
            front: no_output && self.submitting.as_ref().is_some_and(|b| b.front),
            error: String::new(),
        });
    }

    /// 预检与写入使用同一份候选文档，后面某个端口不可用时绝不留下半条链。
    /// 接线允许上游尚未填完，明确选择立即运行时才要求分支已具备执行条件。
    pub(super) fn attach_previews(&mut self, ports: &[(usize, usize)], run: bool) -> Result<()> {
        self.attach_selected(ports, run.then_some(false))
    }

    // None 只接线。Some 保留本次运行的优先级，包括 Ctrl+Shift+Enter。
    fn attach_selected(&mut self, ports: &[(usize, usize)], priority: Option<bool>) -> Result<()> {
        let run = priority.is_some();
        ensure!(!ports.is_empty(), "请先选择需要预览的输出端口");
        if run {
            self.require_server()?;
            ensure!(
                !self.busy && self.runs.len() + self.repeats <= jobs::LIMIT,
                "请等待任务确认或减少运行次数"
            );
            ensure!(self.canvas.prefix.is_some(), "请从底栏「子图」选择具体实例");
        }
        let mut doc = self.doc.clone();
        let g = graph_mut(&mut doc, self.sub);
        let mut added = vec![];
        for &(i, j) in ports {
            ensure!(
                self.g()["nodes"][i]["outputs"][j].is_object(),
                "源端口不存在"
            );
            added.push(append_preview(g, &self.catalog, i, j)?);
        }
        legacy::after_links(g, self.g());
        crate::autogrow::after_links(g, self.g(), &self.catalog);
        crate::switches::after_edit(&mut doc, self.sub);
        let mut targets = vec![];
        if run {
            let next = graph(&doc, self.sub);
            for &i in &added {
                targets.push(
                    self.canvas
                        .output_key(&next["nodes"][i])
                        .context("实例路径已失效")?,
                );
            }
            // 仅允许通过已知根图库的待确认状态。其它错误仍须在写入预览节点前返回。
            prompt::plan_outputs(&doc, &self.catalog, &targets, self.sub.is_none())?;
        }
        self.checkpoint();
        self.doc = doc;
        self.focus_in_graph(added[0]);
        self.canvas.selected = added;
        if let Some(front) = priority {
            self.enqueue_targets(front, targets);
        } else {
            self.status = format!("已接上 {} 个预览 · Ctrl+Z 可一次撤销", ports.len());
        }
        Ok(())
    }

    pub(super) fn preview_window(&mut self, ctx: &egui::Context) {
        let Some(mut dialog) = self.preview_choices.take() else {
            return;
        };
        if self.tabs.id() != dialog.tab
            || self.sub != dialog.sub
            || self.canvas.prefix != dialog.prefix
        {
            return;
        }
        let mut confirm = None;
        let mut cancel = false;
        let modal = egui::Modal::new(egui::Id::unique("preview-outputs")).show(ctx, |ui| {
            ui.set_width((ctx.content_rect().width() - 54.).clamp(290., 610.));
            ui.heading(if dialog.no_output {
                "没有可执行的输出节点"
            } else {
                "选择预览端口"
            });
            ui.label("选择要查看的结果。每个端口会接入独立的预览节点，可一次撤销。");
            if self.sub.is_some() {
                ui.colored_label(
                    C::LIGHT_YELLOW,
                    "正在编辑共享子图，所有实例都会出现新增节点。",
                );
            }
            ui.add(
                egui::TextEdit::singleline(&mut dialog.query)
                    .desired_width(f32::INFINITY)
                    .hint_text("搜索节点编号、名称或端口类型"),
            );
            let query = dialog.query.trim().to_lowercase();
            ui.separator();
            egui::ScrollArea::vertical()
                .max_height(ctx.content_rect().height() * 0.44)
                .show(ui, |ui| {
                    let mut shown = 0;
                    for row in dialog.rows.iter_mut().filter(|r| r.terms.contains(&query)) {
                        shown += 1;
                        ui.push_id(row.source, |ui| {
                            ui.add_enabled(
                                row.missing.is_none(),
                                egui::Checkbox::new(&mut row.chosen, &row.label),
                            );
                            ui.horizontal(|ui| {
                                ui.add_space(20.);
                                ui.weak(&row.detail);
                                if let Some(m) = row.missing {
                                    ui.colored_label(C::LIGHT_YELLOW, format!("后端缺少 {m}"));
                                }
                            });
                            ui.add_space(4.);
                        });
                    }
                    if shown == 0 {
                        ui.weak(if dialog.rows.is_empty() {
                            "当前画布没有可用的输出端口，请检查禁用状态或进入子图。"
                        } else {
                            "没有匹配的端口"
                        });
                    }
                });
            ui.separator();
            let count = dialog.rows.iter().filter(|row| row.chosen).count();
            ui.horizontal_wrapped(|ui| {
                ui.strong(format!("选中 {count} 个"));
                if ui.button("清空选择").clicked() {
                    for row in &mut dialog.rows {
                        row.chosen = false
                    }
                }
                if ui.button("取消").clicked() {
                    cancel = true;
                }
                if ui
                    .add_enabled(count > 0, Button::new("只接上预览"))
                    .clicked()
                {
                    confirm = Some(false);
                }
                if ui
                    .add_enabled(
                        count > 0
                            && !self.busy
                            && self.reconnect.is_none()
                            && self.canvas.prefix.is_some(),
                        Button::new(format!(
                            "接上并{}运行 {} 次",
                            if dialog.front { "优先" } else { "" },
                            self.repeats
                        )),
                    )
                    .on_hover_text(
                        "只执行新增预览及其上游。与常规运行一样，完整工作流随任务发送至后端。",
                    )
                    .on_disabled_hover_text(if self.reconnect.is_some() {
                        "离线时请选择只接上预览"
                    } else {
                        "请选择端口，并从底栏「子图」进入具体实例。"
                    })
                    .clicked()
                {
                    confirm = Some(true);
                }
            });
            if !dialog.error.is_empty() {
                ui.colored_label(C::LIGHT_YELLOW, &dialog.error);
            }
        });
        if modal.should_close() || cancel {
            return;
        }
        if let Some(run) = confirm {
            let ports: Vec<_> = dialog
                .rows
                .iter()
                .filter(|r| r.chosen)
                .map(|r| r.source)
                .collect();
            match self.attach_selected(&ports, run.then_some(dialog.front)) {
                Ok(()) => return,
                Err(e) => dialog.error = format!("{e:#}"),
            }
        }
        self.preview_choices = Some(dialog);
    }
}

#[cfg(test)]
impl Dialog {
    pub(super) fn available(&self) -> Vec<(usize, usize)> {
        self.rows
            .iter()
            .filter(|r| r.missing.is_none())
            .map(|r| r.source)
            .collect()
    }
}

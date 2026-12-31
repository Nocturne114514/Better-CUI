//! 升级窗口只接收后端目录与规则，绝不在回调里应用旧画布下标。
//! 每帧从当前文档列出候选，点击时重新验证。整个选区只写一个历史点。
use super::*;
use crate::migrate::{self, Candidate};

/// 定义与节点在各自数组中的顺序会变。用工作流里的 ID 保存勾选，
/// 不保存候选下标。每次接到新规则时重建整个对话框和规则序号。
#[derive(Clone, PartialEq, Eq, PartialOrd, Ord)]
struct Identity {
    graph: Option<String>,
    node: String,
    old: String,
}

impl Identity {
    fn of(doc: &V, row: Candidate<'_>) -> Self {
        let g = graph(doc, row.scope);
        Self {
            graph: row.scope.map(|_| key(&g["id"])),
            node: key(&g["nodes"][row.index]["id"]),
            old: text(&row.rule["old_node_id"]).into(),
        }
    }
}

/// 只有悬停时才格式化规则。目标相同时，可用参数名、默认值和槽号区别方案。
fn mapping(ui: &mut Ui, rule: &V) {
    ui.set_max_width(440.);
    if rule["input_mapping"].is_null() && rule["output_mapping"].is_null() {
        ui.label("参数和端口按名称匹配");
    }
    for m in list(&rule["input_mapping"]) {
        let to = text(&m["new_id"]);
        if let Some(value) = m.get("set_value") {
            ui.label(format!("预设  {to} = {value}"));
        }
        if let Some(old) = m["old_id"].as_str() {
            ui.label(format!("输入  {old} → {to}"));
        }
    }
    for m in list(&rule["output_mapping"]) {
        ui.label(format!("输出  {} → {}", m["old_idx"], m["new_idx"]));
    }
}

pub(super) struct Dialog {
    pub(super) rules: V,
    pub(super) error: String,
    repair: bool,
    /// 同一个节点最多勾选一个方案。多种映射指向同一类型时也要互斥。
    selected: BTreeMap<Identity, usize>,
}

impl Dialog {
    pub(super) fn new(rules: V) -> Self {
        Self {
            rules,
            error: String::new(),
            repair: false,
            selected: BTreeMap::new(),
        }
    }
}

impl App {
    pub(crate) fn showing_upgrades(&self) -> bool {
        self.upgrade_rules.is_some()
    }

    pub fn upgrades(&mut self, ctx: &egui::Context, snapshot: bool) -> Result<()> {
        self.require_server()?;
        let base = self.base.clone();
        if snapshot {
            let rules = backend::replacements(&base)?;
            self.event(ctx, Event::Catalog(backend::catalog(&base)?));
            self.event(ctx, Event::Replacements(rules));
        } else {
            self.busy = true;
            self.status = "正在读取后端升级规则…".into();
            let tx = self.tx.clone();
            std::thread::spawn(move || {
                let work = || -> Result<Event> {
                    let rules = backend::replacements(&base)?;
                    let _ = tx.send(Event::Catalog(backend::catalog(&base)?));
                    Ok(Event::Replacements(rules))
                };
                let _ = tx.send(
                    work().unwrap_or_else(|e| Event::Error(format!("无法读取升级规则 · {e:#}"))),
                );
            });
        }
        Ok(())
    }

    pub(super) fn migrate_nodes(&mut self, rows: &[Candidate<'_>], repair: bool) -> Result<()> {
        let next = migrate::apply(&self.doc, &self.catalog, rows, repair)?;
        let scope = self.current_id();
        self.checkpoint();
        self.doc = next;
        self.inline = None;
        self.restore_scope(scope);
        self.status = format!("已升级 {} 个节点 · Ctrl+Z 撤销", rows.len());
        Ok(())
    }

    pub(super) fn upgrade_window(&mut self, ctx: &egui::Context) {
        let Some(mut dialog) = self.upgrade_rules.take() else {
            return;
        };
        let rows = migrate::candidates(&self.doc, &self.catalog, &dialog.rules);
        let mut chosen = None;
        // 仅按工作流声明的来源分组。缺少来源时按旧类型拆开，避免把所有
        // 未知插件当成一个包升级。组内保持文档顺序，不改变迁移顺序。
        let mut groups = BTreeMap::new();
        let mut plans = BTreeMap::new();
        let ids: Vec<_> = rows
            .iter()
            .map(|&row| Identity::of(&self.doc, row))
            .collect();
        for (i, &row) in rows.iter().enumerate() {
            let n = &graph(&self.doc, row.scope)["nodes"][row.index];
            let source = crate::compat::source(n);
            let group = if source == "来源未知" {
                ("类型", text(&n["type"]))
            } else {
                ("来源", source)
            };
            groups.entry(group).or_insert_with(Vec::new).push(i);
            plans.entry(&ids[i]).or_insert_with(Vec::new).push(row.plan);
        }
        let selected = &mut dialog.selected;
        // 目录刷新使候选消失时，不得让已不可见的勾选参与提交。
        selected.retain(|id, plan| plans.get(id).is_some_and(|p| p.contains(plan)));
        let modal = egui::Modal::new(egui::Id::unique("upgrade-nodes")).show(ctx, |ui| {
            ui.set_width((ctx.content_rect().width() - 60.).clamp(260., 620.));
            ui.heading("升级旧节点");
            ui.label("仅修改当前工作流。共享子图的所有实例会同步改变。");
            let conflict = rows.len() != plans.len();
            if conflict {
                ui.label("部分节点有多个方案，请逐项勾选。每个节点只能选一项。");
            } else {
                ui.weak("可跨组勾选。升级后请核对参数，Ctrl+Z 可整批撤销。");
            }
            ui.separator();
            if rows.is_empty() {
                ui.label("此后端没有适用于当前工作流的升级规则。");
            }
            egui::ScrollArea::vertical()
                .max_height(ctx.content_rect().height() * 0.45)
                .show(ui, |ui| {
                    for ((kind, name), indices) in &groups {
                        let multiple = indices.len() > 1;
                        let ambiguous =
                            conflict && indices.iter().any(|&i| plans[&ids[i]].len() > 1);
                        if multiple || *kind == "来源" {
                            ui.horizontal(|ui| {
                                let title = format!("{kind}  ·  {name}");
                                ui.vertical(|ui| {
                                    ui.set_width(
                                        ui.available_width() - if multiple { 124. } else { 0. },
                                    );
                                    ui.add(
                                        egui::Label::new(RichText::new(&title).strong()).truncate(),
                                    )
                                    .on_hover_text(&title);
                                });
                                if multiple
                                    && ui
                                        .add_enabled(
                                            !ambiguous,
                                            Button::new(format!("升级本组  ({})", indices.len())),
                                        )
                                        .clicked()
                                {
                                    chosen = Some(indices.clone());
                                }
                            });
                        }
                        for &i in indices {
                            let row = rows[i];
                            let g = graph(&self.doc, row.scope);
                            let id = &ids[i];
                            let mut checked = selected.get(id) == Some(&row.plan);
                            let name = if row.scope.is_none() {
                                "主图"
                            } else {
                                text(&g["name"])
                            };
                            let mut label = format!("{name}  ·  #{}", id.node);
                            if plans[id].len() > 1 {
                                label.push_str(&format!("  ·  方案 {}", row.plan + 1));
                            }
                            ui.horizontal(|ui| {
                                ui.vertical(|ui| {
                                    ui.set_width(ui.available_width() - 118.);
                                    ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Truncate);
                                    if ui
                                        .checkbox(&mut checked, &label)
                                        .on_hover_text(&label)
                                        .changed()
                                    {
                                        if checked {
                                            selected.insert(id.clone(), row.plan);
                                        } else {
                                            selected.remove(id);
                                        }
                                        dialog.error.clear();
                                    }
                                    let line = format!(
                                        "{}  →  {}",
                                        id.old,
                                        text(&row.rule["new_node_id"])
                                    );
                                    ui.add(egui::Label::new(&line).truncate())
                                        .on_hover_text(&line);
                                });
                                ui.weak("映射").on_hover_ui(|ui| mapping(ui, row.rule));
                                if ui.add_sized([58., 28.], Button::new("升级")).clicked() {
                                    chosen = Some(vec![i])
                                }
                            });
                        }
                        ui.separator();
                    }
                });
            if !rows.is_empty() {
                ui.checkbox(&mut dialog.repair, "同时修复所选画布的输出索引")
                    .on_hover_text("仅重建连线表中已有的输出引用。输入不一致时取消整个升级。");
            }
            if !dialog.error.is_empty() {
                ui.colored_label(C::LIGHT_RED, &dialog.error);
            }
            ui.horizontal_wrapped(|ui| {
                if ui.button("关闭").clicked() {
                    ui.close()
                }
                if rows.len() > 1
                    && !conflict
                    && ui.button(format!("全部升级  ({})", rows.len())).clicked()
                {
                    chosen = Some((0..rows.len()).collect());
                }
                if !rows.is_empty()
                    && ui
                        .add_enabled(
                            !selected.is_empty(),
                            Button::new(
                                RichText::new(format!("升级已选  ({})", selected.len()))
                                    .color(C::WHITE),
                            )
                            .fill(C::from_rgb(44, 98, 199)),
                        )
                        .clicked()
                {
                    chosen = Some(
                        rows.iter()
                            .enumerate()
                            .filter_map(|(i, &row)| {
                                (selected.get(&ids[i]) == Some(&row.plan)).then_some(i)
                            })
                            .collect(),
                    );
                }
            });
        });
        if let Some(indices) = chosen {
            let batch: Vec<_> = indices.iter().map(|&i| rows[i]).collect();
            match self.migrate_nodes(&batch, dialog.repair) {
                Ok(()) => return,
                Err(e) => dialog.error = format!("未修改工作流 · {e:#}"),
            }
        }
        if !modal.should_close() {
            self.upgrade_rules = Some(dialog)
        }
    }
}

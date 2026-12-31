//! 子图端口面板。索引仅在当前文档快照有效，提交后从最新定义选中移动后的行。
//! 删除和断开都先展示实际范围，执行失败时保留对话框和原始工作流。
use super::ports::{Change, display, side};
use crate::{canvas::BLUE, graph::*};
use egui::{Button, Color32 as C, Context, Key, RichText};
use serde_json::Value as V;

pub struct Editor {
    pub input: bool,
    pub index: usize,
    pub close: bool,
    pub error: String,
    label: String,
    focus: bool,
    confirm: Option<Change>,
}

impl Editor {
    pub fn new(g: &V, input: bool, index: usize) -> Self {
        let index = index.min(list(&g[side(input)]).len().saturating_sub(1));
        Self {
            input,
            index,
            close: false,
            error: String::new(),
            label: text(&g[side(input)][index]["label"]).into(),
            focus: true,
            confirm: None,
        }
    }

    /// 同一份定义可能出现在主图和任意其他子图，统计文档中的实际端口，
    /// 不把父实例运行次数乘进连线数量。
    fn usage(&self, doc: &V, g: &V) -> (usize, usize) {
        let field = side(self.input);
        let name = &g[field][self.index]["name"];
        let mut instances = 0;
        let mut wires = 0;
        for n in std::iter::once(doc)
            .chain(subgraphs(doc))
            .flat_map(|a| list(&a["nodes"]))
        {
            if n["type"] != g["id"] {
                continue;
            }
            instances += 1;
            if let Some(p) = list(&n[field]).iter().find(|p| &p["name"] == name) {
                wires += if self.input {
                    usize::from(!p["link"].is_null())
                } else {
                    list(&p["links"]).len()
                };
            }
        }
        (instances, wires)
    }

    pub fn show(&mut self, ctx: &Context, doc: &V, sub: usize) -> Option<Change> {
        let g = graph(doc, Some(sub));
        let mut action = None;
        let modal = egui::Modal::new(egui::Id::unique("subgraph-ports"));
        let modal = modal.show(ctx, |ui| {
            ui.set_width(588.);
            ui.horizontal(|ui| {
                ui.heading("子图端口");
                ui.weak(text(&g["name"]));
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    self.close = ui.button("关闭").clicked();
                });
            });
            ui.separator();
            ui.horizontal(|ui| {
                for (input, title) in [(true, "输入"), (false, "输出")] {
                    let count = list(&g[side(input)]).len();
                    if ui
                        .selectable_label(self.input == input, format!("{title}  {count}"))
                        .clicked()
                    {
                        *self = Self::new(g, input, 0);
                    }
                }
            });
            let ports = list(&g[side(self.input)]);
            if ports.is_empty() {
                ui.add_space(12.);
                ui.label("暂无端口。将节点插槽拖到边界卡片的加号可新增端口。");
                return;
            }
            ui.columns(2, |cols| {
                let scroll = egui::ScrollArea::vertical()
                    .id_salt(("ports", self.input))
                    .max_height(269.)
                    .auto_shrink([false, false]);
                scroll.show(&mut cols[0], |ui| {
                    for (i, p) in ports.iter().enumerate() {
                        let row = ui.add_sized(
                            [ui.available_width(), 27.],
                            Button::selectable(
                                i == self.index,
                                format!("{}    {}    ·    {}", i + 1, display(p), text(&p["type"])),
                            )
                            .truncate(),
                        );
                        if self.focus && i == self.index {
                            row.scroll_to_me(Some(egui::Align::Center));
                        }
                        if row.on_hover_text(display(p)).clicked() {
                            *self = Self::new(g, self.input, i);
                        }
                    }
                });
                self.details(&mut cols[1], doc, g, ports, &mut action);
            });
            ui.separator();
            if self.error.is_empty() {
                ui.weak("修改会同步到所有实例。关闭面板后按 Ctrl+Z 撤销。");
            } else {
                ui.colored_label(C::LIGHT_RED, &self.error);
            }
        });
        if modal.should_close() {
            self.close = true;
        }
        action
    }

    /// 选中另一行即退出确认状态。输入框按协议名区分编辑历史，不能把上一行的
    /// 文本撤销到当前端口。执行变更前不修改共享定义。
    fn details(
        &mut self,
        ui: &mut egui::Ui,
        doc: &V,
        g: &V,
        ports: &[V],
        action: &mut Option<Change>,
    ) {
        let port = &ports[self.index];
        let (instances, external) = self.usage(doc, g);
        let internal = list(&port["linkIds"]).len();
        let key = text(&port["name"]);
        ui.add(
            egui::Label::new(
                RichText::new(format!("{}  ·  {key}", text(&port["type"]))).color(BLUE),
            )
            .truncate(),
        )
        .on_hover_text(key);
        ui.weak(format!(
            "{instances} 个实例    内部 {internal} 条线    外部 {external} 条线"
        ));
        ui.separator();
        if let Some(confirm) = &self.confirm {
            let remove = matches!(confirm, Change::Remove);
            ui.colored_label(
                C::LIGHT_RED,
                if remove {
                    "删除共享端口？"
                } else {
                    "断开内部连线？"
                },
            );
            ui.label(if remove {
                format!(
                    "将从所有实例移除此端口，断开 {} 条线。提升参数恢复内部值。",
                    external + internal
                )
            } else {
                format!("断开 {internal} 条内部连线，保留实例端口和外部接线。")
            });
            let choice = confirm.clone();
            ui.horizontal(|ui| {
                if ui.button("取消").clicked() {
                    self.confirm = None;
                }
                if ui
                    .button(if remove {
                        "确认删除"
                    } else {
                        "确认断开"
                    })
                    .clicked()
                {
                    *action = Some(choice);
                }
            });
            return;
        }
        ui.label("显示名称");
        let edit = ui.add(
            egui::TextEdit::singleline(&mut self.label)
                .id_salt(("port-label", self.input, key))
                .hint_text(key)
                .desired_width(f32::INFINITY),
        );
        if self.focus {
            edit.request_focus();
            self.focus = false;
        }
        let changed = self.label.trim() != text(&port["label"]);
        ui.horizontal(|ui| {
            if ui.add_enabled(changed, Button::new("应用名称")).clicked()
                || (changed && edit.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter)))
            {
                *action = Some(Change::Label(self.label.clone()));
            }
            if ui
                .add_enabled(self.index > 0, Button::new("↑ 上移"))
                .clicked()
            {
                *action = Some(Change::Move(self.index - 1));
            }
            if ui
                .add_enabled(self.index + 1 < ports.len(), Button::new("↓ 下移"))
                .clicked()
            {
                *action = Some(Change::Move(self.index + 1));
            }
        });
        ui.weak("清空名称可恢复默认显示。");
        ui.add_space(8.);
        ui.horizontal(|ui| {
            if ui
                .add_enabled(internal > 0, Button::new("断开内部连线…"))
                .clicked()
            {
                self.confirm = Some(Change::Disconnect);
            }
            if ui
                .button(RichText::new("删除端口…").color(C::LIGHT_RED))
                .clicked()
            {
                self.confirm = Some(Change::Remove);
            }
        });
    }
}

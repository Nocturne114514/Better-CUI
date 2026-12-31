//! API 导出使用当前完整工作流的瞬时快照。默认展示展开后的节点和数量，
//! 含提示词的完整内容仅在用户选择复制或新建文件时离开内存。
use super::*;

pub(super) struct Dialog {
    tab: u64,
    api: V,
    outputs: usize,
    // 只建立一次行号索引，长图滚动时无需扫描前面所有节点。
    ids: Vec<String>,
    painted: usize,
    // 点击「重新抽取」前预览和实际导出必须完全相同，不能随 UI 帧重新编译。
    prompts: Vec<crate::dynamic_prompt::Field>,
    reveal: bool,
    name: String,
    feedback: String,
}

impl App {
    /// 不访问网络，不推进随机种子，也不改动正在编辑的路径和保存标记。
    /// 目录来自用户已连接的后端，或用户主动打开的本地快照。
    pub(crate) fn prepare_api(&mut self) -> Result<()> {
        ensure!(self.catalog.is_object(), "请先连接后端或打开离线节点目录");
        let mut prompts = Vec::new();
        let api = prompt::export_with_prompts(&self.doc, &self.catalog, Some(&mut prompts))?;
        let outputs = prompt::output_count(&api, &self.catalog);
        let stem = self
            .path
            .as_deref()
            .and_then(|p| p.file_stem())
            .and_then(|s| s.to_str())
            .unwrap_or("workflow");
        self.api_dialog = Some(Dialog {
            tab: self.tabs.id(),
            ids: api
                .as_object()
                .context("无效 API 图")?
                .keys()
                .cloned()
                .collect(),
            painted: 0,
            prompts,
            reveal: false,
            api,
            outputs,
            name: format!("{stem}.api.json"),
            feedback: String::new(),
        });
        Ok(())
    }

    /// 仅在用户显式请求展示正文时进入结果视图。普通 API 预览仍隐藏正文。
    pub(crate) fn reveal_prompt_preview(&mut self) -> Result<()> {
        let d = self.api_dialog.as_mut().context("请先打开 API 导出窗口")?;
        ensure!(
            !d.prompts.is_empty(),
            "没有可展开的动态提示词，请核对节点目录与控件内容"
        );
        d.reveal = true;
        Ok(())
    }

    /// 只报告汇总，不输出用户节点名或参数。必须真正绘制过对话框，
    /// 且整个探针期间没有入队或修改文档。
    pub(super) fn verify_api_preview(&self) -> Result<()> {
        let d = self.api_dialog.as_ref().context("API 导出窗口未保持打开")?;
        ensure!(
            d.painted > 0 && self.doc == self.saved && self.serial == 0,
            "API 预览状态异常"
        );
        println!(
            "api_preview nodes={} outputs={} paints={} submitted=0 unchanged=true templates={} revealed={}",
            d.ids.len(),
            d.outputs,
            d.painted,
            d.prompts.len(),
            d.reveal
        );
        Ok(())
    }

    pub(super) fn api_window(&mut self, ctx: &egui::Context) {
        let Some(mut dialog) = self.api_dialog.take() else {
            return;
        };
        if dialog.tab != self.tabs.id() {
            return;
        }
        let mut close = false;
        let modal = egui::Modal::new(egui::Id::unique("api-export")).show(ctx, |ui| {
            let size = ctx.content_rect().size();
            ui.set_width((size.x - 56.).clamp(280., 590.));
            dialog.painted += 1;
            ui.horizontal_wrapped(|ui| {
                ui.heading("导出 API 格式");
                ui.weak(format!(
                    "整图 · {} 个节点 · {} 个输出",
                    dialog.ids.len(),
                    dialog.outputs
                ));
            });
            if dialog.outputs == 0 {
                ui.colored_label(
                    C::LIGHT_YELLOW,
                    "当前是无输出草稿。可以导出，运行前请接上预览或其他输出。",
                );
            }
            if self.sub.is_some() {
                ui.weak("包含父图与所有启用的子图实例。");
            }
            if !dialog.prompts.is_empty() {
                ui.horizontal_wrapped(|ui| {
                    ui.toggle_value(
                        &mut dialog.reveal,
                        format!("查看动态提示词 · {}", dialog.prompts.len()),
                    );
                    if dialog.reveal && ui.button("重新抽取").clicked() {
                        dialog.feedback =
                            match crate::dynamic_prompt::redraw(&mut dialog.api, &dialog.prompts) {
                                Ok(()) => "已更新导出结果，工作流仍保留模板".to_owned(),
                                Err(err) => err.to_string(),
                            };
                    }
                    ui.weak("本次导出使用当前结果，排队时会重新抽取。");
                });
            }
            ui.separator();
            if dialog.reveal {
                // 和节点摘要共用空间。长提示词只排版可见行的开头，复制与保存始终使用完整值。
                egui::ScrollArea::vertical()
                    .id_salt("dynamic-results")
                    .max_height((size.y - 340.).clamp(70., 312.))
                    .show_rows(ui, 48., dialog.prompts.len(), |ui, range| {
                        for f in &dialog.prompts[range] {
                            let row = &dialog.api[&f.id];
                            let sample = text(&row["inputs"][&f.key]);
                            let mut chars = sample.chars();
                            let mut head: String = chars.by_ref().take(280).collect();
                            if chars.next().is_some() {
                                head.push('…');
                            }
                            let title =
                                format!("#{}  {}  ·  {}", f.id, text(&row["class_type"]), f.key);
                            ui.add_sized(
                                [ui.available_width(), 21.],
                                egui::Label::new(RichText::new(title).color(BLUE))
                                    .truncate()
                                    .halign(Align::LEFT),
                            );
                            let line = if head.is_empty() {
                                "（空字符串）".to_owned()
                            } else {
                                // Windows 默认中文字体未必包含回车箭头。单行摘要显式
                                // 标出换行，悬停时直接给出保留原排版的正文片段。
                                head.replace("\r\n", "\n")
                                    .replace(['\r', '\n'], " 〔换行〕 ")
                            };
                            ui.add_sized(
                                [ui.available_width(), 21.],
                                egui::Label::new(line).truncate().halign(Align::LEFT),
                            )
                            .on_hover_ui(|ui| {
                                ui.set_max_width(480.);
                                ui.label(&head);
                            });
                        }
                    });
            } else {
                // 长文本和内嵌媒体可能很大。仅遍历节点摘要，避免每帧格式化整个 JSON。
                egui::ScrollArea::vertical()
                    .max_height((size.y - 300.).clamp(70., 312.))
                    .show_rows(ui, 23., dialog.ids.len(), |ui, range| {
                        for id in &dialog.ids[range] {
                            let node = &dialog.api[id];
                            let class = text(&node["class_type"]);
                            ui.horizontal(|ui| {
                                ui.set_min_height(23.);
                                ui.add_sized(
                                    [72., 20.],
                                    egui::Label::new(RichText::new(format!("#{id}")).color(BLUE))
                                        .truncate(),
                                );
                                let count = node["inputs"].as_object().map_or(0, |m| m.len());
                                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                    ui.weak(format!("{count} 项输入"));
                                    if self.catalog[class]["output_node"] == true {
                                        ui.colored_label(C::from_rgb(115, 217, 186), "输出");
                                    }
                                    ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                                        ui.add(egui::Label::new(class).truncate());
                                    });
                                });
                            });
                        }
                    });
            }
            if dialog.ids.is_empty() {
                ui.weak("没有启用的执行节点，导出结果为空对象。");
            }
            ui.separator();
            ui.label("文件包含提示词、文件名和节点参数，不保留画布布局。");
            ui.weak("只写入新文件。当前工作流和运行队列保持不变。");
            if !dialog.feedback.is_empty() {
                ui.colored_label(C::LIGHT_YELLOW, &dialog.feedback);
            }
            ui.add_space(4.);
            ui.horizontal_wrapped(|ui| {
                if ui.button("取消").clicked() {
                    close = true;
                }
                if ui.button("复制 API JSON").clicked() {
                    match serde_json::to_string_pretty(&dialog.api) {
                        Ok(json) => {
                            ctx.copy_text(json);
                            dialog.feedback = "已请求复制完整 API 图至剪贴板".into();
                        }
                        Err(e) => dialog.feedback = e.to_string(),
                    }
                }
                if ui
                    .add(
                        Button::new(RichText::new("导出 JSON…").color(C::from_rgb(15, 28, 48)))
                            .fill(BLUE),
                    )
                    .clicked()
                    && let Some(path) = rfd::FileDialog::new()
                        .add_filter("API JSON", &["json"])
                        .set_file_name(&dialog.name)
                        .save_file()
                {
                    match crate::graph::write_new_json(&path, &dialog.api) {
                        Ok(()) => {
                            self.status = format!("API 已导出 · {} 个节点", dialog.ids.len());
                            close = true;
                        }
                        Err(e) => dialog.feedback = e.to_string(),
                    }
                }
            });
        });
        if !close && !modal.should_close() {
            self.api_dialog = Some(dialog);
        }
    }
}

/// 真实点击预览和重抽，不依赖两次随机结果必须不同。通过快照内容与反馈验证
/// 重绘没有顺带再抽一次，导出预览不应修改编辑文档或产生历史记录。
#[cfg(test)]
#[test]
fn dynamic_prompt_dialog() -> Result<()> {
    use crate::app::{output_tests::click, tests::tick};
    let ctx = egui::Context::default();
    let doc = parse(include_str!("../../examples/dynamic-prompts.json"))?;
    let mut a = App::new(doc.clone(), None, String::new());
    a.catalog = json!({
        "CreateBoundingBoxes":{"input":{"required":{"width":["INT"],"height":["INT"],"editor_state":["BOUNDING_BOXES",{"default":[]}]},
          "optional":{"last_incoming":["BOUNDING_BOXES",{"default":[],"socketless":true}]}},"output_node":true},
        "Flux3LayoutPrompt":{"input":{"required":{"prompt":["STRING",{"dynamicPrompts":true}],"element":["ARRAY"]}}},
        "PreviewAny":{"input":{"required":{"source":["*"]}},"output_node":true}
    });
    let boxes = prompt::create(
        "CreateBoundingBoxes",
        &a.catalog["CreateBoundingBoxes"],
        [0., 0.],
    );
    assert_eq!(list(&boxes["inputs"]).len(), 3);
    assert_eq!(list(&boxes["widgets_values"]).len(), 4);
    a.prepare_api()?;
    assert!(!a.api_dialog.as_ref().unwrap().reveal);
    click(&ctx, &mut a, "查看动态提示词 · 1");
    assert!(a.api_dialog.as_ref().unwrap().reveal);
    click(&ctx, &mut a, "重新抽取");
    let d = a.api_dialog.as_ref().unwrap();
    assert!(d.feedback.starts_with("已更新"));
    let snapshot = d.api.clone();
    assert_eq!(
        snapshot["1"]["inputs"]["editor_state"],
        json!({"__value__":[]})
    );
    assert!(text(&snapshot["2"]["inputs"]["prompt"]).contains("灯塔。\n"));
    for _ in 0..8 {
        tick(&ctx, &mut a, vec![]);
    }
    a.verify_api_preview()?;
    assert_eq!(snapshot, a.api_dialog.as_ref().unwrap().api);
    click(&ctx, &mut a, "取消");
    assert!(a.doc == doc && a.saved == doc && a.api_dialog.is_none() && a.undo.is_empty());
    Ok(())
}

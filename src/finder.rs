//! 离线工作流查找。只索引标题、节点编号、类型和图名，不读取提示词和模型路径。
//! 每次打开构建一次。修改文档会关闭查找器，结果下标不能跨编辑或撤销复用。
use crate::compat::{self, Report, State};
use crate::graph::{class_title, graph, key, list, subgraphs, text, title};
use egui::{Context, Key};
use serde_json::Value as V;

struct Entry {
    scope: Option<usize>,
    idx: usize,
    id: String,
    label: String,
    terms: String,
    detail: Option<(State, String)>,
}

pub struct Finder {
    entries: Vec<Entry>,
    query: String,
    matches: Vec<usize>,
    row: usize,
    focus: bool,
    summary: Option<String>,
}

pub enum Outcome {
    Pending,
    Close,
    Jump(Option<usize>, usize),
}

impl Finder {
    pub fn new(doc: &V, current: Option<usize>, catalog: &V) -> Self {
        let mut entries = Vec::new();
        // 先显示当前图。共享定义只列一次，不把多个父实例误解为多个独立节点。
        let others = std::iter::once(None).chain((0..subgraphs(doc).len()).map(Some));
        for scope in std::iter::once(current).chain(others.filter(|s| *s != current)) {
            let g = graph(doc, scope);
            let name = match scope {
                None => "主图".to_string(),
                Some(i) => format!("子图 {}  {}", i + 1, text(&g["name"])),
            };
            for (idx, n) in list(&g["nodes"]).iter().enumerate() {
                let id = key(&n["id"]);
                let class = text(&n["type"]);
                let meta = &catalog[class];
                let title = crate::graph::instance_title(n, subgraphs(doc))
                    .unwrap_or_else(|| title(n, meta));
                let label = format!("#{id}    {title}    ·    {name}");
                let terms = format!(
                    "{label} {class} {} {}",
                    class_title(class, meta),
                    text(&meta["display_name"])
                )
                .to_lowercase();
                entries.push(Entry {
                    scope,
                    idx,
                    id,
                    label,
                    terms,
                    detail: None,
                });
            }
        }
        Self::from_entries(entries, None)
    }

    /// 诊断复用定位操作，因此跨图跳转、滚动和撤销的规则与普通查找一致。
    /// 来源及版本都是文件自报的信息，在未连接注册表时也可过滤。
    pub fn missing(doc: &V, report: &Report) -> Self {
        let mut issues: Vec<_> = report.issues.iter().collect();
        issues.sort_by_key(|e| {
            let n = &graph(doc, e.scope)["nodes"][e.idx];
            (e.state, compat::source(n), text(&n["type"]))
        });
        let entries = issues
            .into_iter()
            .map(|e| {
                let g = graph(doc, e.scope);
                let n = &g["nodes"][e.idx];
                let id = key(&n["id"]);
                let class = text(&n["type"]);
                let group = e.scope.map_or_else(
                    || "主图".to_owned(),
                    |i| format!("子图 {}  {}", i + 1, text(&g["name"])),
                );
                let label = format!("#{}    {}    ·    {}", id, class, group);
                let mut detail = compat::source(n).to_owned();
                let ver = text(&n["properties"]["ver"]);
                if !ver.is_empty() {
                    detail.push_str(&format!("    ·    {ver}"));
                }
                // 文档里的时间线错位与插件缺失可以同时发生。状态仍只计一次，
                // 使用具体字段名供搜索，不能将所有不兼容节点都标成图库。
                if crate::loop_video::invalid(n) {
                    detail =
                        format!("音频时间线 · 帧率或生成策略异常，可在属性中修复    ·    {detail}");
                } else if crate::board::invalid_mode(n) {
                    detail = format!("{}    ·    {detail}", crate::board::INVALID_MODE);
                } else if e.state == State::Incompatible && class == crate::board::CLASS {
                    detail =
                        format!("图库缺少随机模式或种子控件，或控件类型不匹配    ·    {detail}");
                } else if e.state == State::Incompatible {
                    detail = format!("保存的控件、具名值或后端字段不匹配    ·    {detail}");
                }
                let terms = format!("{label} {detail} {} {}", e.state.label(), text(&n["title"]))
                    .to_lowercase();
                Entry {
                    scope: e.scope,
                    idx: e.idx,
                    id,
                    label,
                    terms,
                    detail: Some((e.state, detail)),
                }
            })
            .collect();
        let suffix = if report.incompatible > 0 {
            format!(
                "{} 种缺失会阻止提交，另有 {} 个节点版本不兼容",
                report.required.len(),
                report.incompatible
            )
        } else if !report.required.is_empty() {
            format!("其中 {} 种会阻止提交", report.required.len())
        } else if !report.has_output {
            "未发现启用的输出节点".to_owned()
        } else {
            "启用的节点类型均已注册".to_owned()
        };
        let summary = format!(
            "{} 个节点    ·    缺少 {} 种类型    ·    {suffix}",
            report.issues.len(),
            report.missing.len()
        );
        Self::from_entries(entries, Some(summary))
    }

    fn from_entries(entries: Vec<Entry>, summary: Option<String>) -> Self {
        Self {
            summary,
            matches: (0..entries.len()).collect(),
            entries,
            query: String::new(),
            row: 0,
            focus: true,
        }
    }
    fn filter(&mut self) {
        self.row = 0;
        let q = self.query.to_lowercase();
        self.matches.clear();
        self.matches.extend(
            self.entries
                .iter()
                .enumerate()
                .filter(|(_, e)| {
                    q.split_whitespace()
                        .all(|word| match word.strip_prefix('#') {
                            Some(id) if !id.is_empty() => e.id.eq_ignore_ascii_case(id),
                            _ => e.terms.contains(word),
                        })
                })
                .map(|(i, _)| i),
        );
    }

    /// 固定高度的虚拟列表只绘制可见项。方向键改变选中行时一起移动滚动条。
    pub fn show(&mut self, ctx: &Context) -> Outcome {
        let mut jump = false;
        let mut close = false;
        let dialog = egui::Modal::new(egui::Id::unique("find-in-workflow")).show(ctx, |ui| {
            let diagnostic = self.summary.is_some();
            let width: f32 = if diagnostic { 600. } else { 510. };
            ui.set_width(width.min((ctx.content_rect().width() - 48.).max(220.)));
            ui.horizontal(|ui| {
                ui.heading(if diagnostic {
                    "节点兼容性"
                } else {
                    "定位节点"
                });
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    close = ui.button("关闭").clicked();
                });
            });
            if let Some(summary) = &self.summary {
                ui.label(summary);
                if !self.entries.is_empty() {
                    ui.weak("来源和版本取自工作流。后端安装或启用插件后，点击「刷新节点」复查。");
                } else {
                    ui.weak("目录检查不验证模型文件、节点输入或插件运行环境。");
                }
            }
            let input = ui.add(
                egui::TextEdit::singleline(&mut self.query)
                    .desired_width(f32::INFINITY)
                    .hint_text(if diagnostic {
                        "搜索插件、类型、状态、图名或 #编号"
                    } else {
                        "输入标题、类型、图名或 #编号"
                    }),
            );
            if self.focus {
                input.request_focus();
                self.focus = false;
            }
            let nudge = ctx.input(|i| {
                i.key_pressed(Key::ArrowDown) as isize - i.key_pressed(Key::ArrowUp) as isize
            });
            if input.changed() {
                self.filter();
            }
            let count = self.matches.len();
            if count > 0 {
                self.row = (self.row as isize + nudge).rem_euclid(count as isize) as usize;
                jump = ctx.input(|i| i.key_pressed(Key::Enter) && !i.modifiers.command);
            }
            ui.weak(format!(
                "{count} 个匹配    ↑ ↓ 选择    Enter 定位    Esc 取消"
            ));
            let height = if diagnostic { 48. } else { 26. };
            let viewport = (ctx.content_rect().height() - 222.).clamp(height, 300.);
            let mut scroll = egui::ScrollArea::vertical()
                .max_height(viewport)
                .auto_shrink([false, false]);
            if input.changed() || nudge != 0 {
                scroll = scroll.vertical_scroll_offset(
                    (self.row as f32 * (height + ui.spacing().item_spacing.y)
                        - (viewport - height) / 2.)
                        .max(0.),
                );
            }
            scroll.show_rows(ui, height, count, |ui, rows| {
                for i in rows {
                    let e = &self.entries[self.matches[i]];
                    let clicked = if let Some((state, detail)) = &e.detail {
                        // 明确留出两行，过长的类名和提交号通过悬停完整显示。
                        let (rect, response) = ui.allocate_exact_size(
                            egui::vec2(ui.available_width(), height),
                            egui::Sense::click(),
                        );
                        let fill = if i == self.row {
                            egui::Color32::from_rgb(36, 57, 85)
                        } else if response.hovered() {
                            ui.visuals().widgets.hovered.bg_fill
                        } else {
                            ui.visuals().faint_bg_color
                        };
                        let paint = ui.painter_at(rect);
                        paint.rect_filled(rect, 5, fill);
                        let color = if matches!(*state, State::Required | State::Incompatible) {
                            egui::Color32::from_rgb(255, 151, 143)
                        } else {
                            egui::Color32::from_rgb(220, 195, 147)
                        };
                        for (x, y, value, tint) in [
                            (10., 14., state.label(), color),
                            (100., 14., &e.label, egui::Color32::WHITE),
                            (100., 34., detail, egui::Color32::from_gray(188)),
                        ] {
                            paint.text(
                                rect.min + egui::vec2(x, y),
                                egui::Align2::LEFT_CENTER,
                                value,
                                egui::FontId::proportional(14.),
                                tint,
                            );
                        }
                        response
                            .on_hover_text(format!("{}    {}\n{detail}", state.label(), e.label))
                            .clicked()
                    } else {
                        ui.add_sized(
                            [ui.available_width(), height],
                            egui::Button::selectable(i == self.row, &e.label).truncate(),
                        )
                        .on_hover_text(&e.label)
                        .clicked()
                    };
                    if clicked {
                        self.row = i;
                        jump = true;
                    }
                }
            });
        });
        if close || dialog.should_close() {
            Outcome::Close
        } else if jump && let Some(i) = self.matches.get(self.row) {
            let e = &self.entries[*i];
            Outcome::Jump(e.scope, e.idx)
        } else {
            Outcome::Pending
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn timeline_recovery_diagnostic_has_independent_reason() {
        let doc: V =
            serde_json::from_str(include_str!("../examples/timeline-recovery.json")).unwrap();
        for (catalog, state) in [
            (json!({}), State::Required),
            (json!({"MMAudioTimelineSampler":{}}), State::Incompatible),
        ] {
            let report = Report::scan(&doc, &catalog);
            assert_eq!(report.issues.len(), 1);
            assert_eq!(report.issues[0].state, state);
            let mut finder = Finder::missing(&doc, &report);
            finder.query = "帧率 #1".into();
            finder.filter();
            assert_eq!(finder.matches, [0]);
            for term in ["图库", "车站", "汽笛"] {
                finder.query = term.into();
                finder.filter();
                assert!(finder.matches.is_empty());
            }
        }
    }
}

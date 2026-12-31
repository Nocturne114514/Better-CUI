//! 局部运行前，沿真实实例路径逐个编译当前画布及子图的输出。只保存诊断和选择，
//! 不缓存 API 图或输入参数。这样既不会按帧编译，也不会复用过期的执行图。
use super::*;

struct Row {
    address: (Option<usize>, usize),
    // 一份定义可以有多个实例。仅在该实例的第一行前显示标题。
    heading: Option<String>,
    id: String,
    label: String,
    // 保留结构化错误。缺少上游时定位实际故障节点，不能从译文猜节点号。
    result: Result<prompt::BranchPlan>,
    chosen: bool,
}

pub(super) struct Dialog {
    tab: u64,
    sub: Option<usize>,
    prefix: String,
    rows: Vec<Row>,
    local: usize,
    nested: bool,
    limited: bool,
    missing: String,
    error: String,
    frames: usize,
}

impl Dialog {
    /// 单路成功不保证组合成功。确认时再校验整组，绝不把空列表传给全图入口。
    fn targets(&self, app: &App) -> Result<Vec<String>> {
        ensure!(self.current(app), "已切换画布，请重新检查");
        let mut targets = Vec::new();
        for row in self.visible().iter().filter(|r| r.chosen) {
            ensure!(
                row.result.is_ok() && execution::output_address(&app.doc, &row.id)? == row.address,
                "输出已变更，请重新检查"
            );
            targets.push(row.id.clone());
        }
        ensure!(!targets.is_empty(), "请勾选需要运行的输出");
        prompt::plan_outputs(&app.doc, &app.catalog, &targets, app.sub.is_none())?;
        Ok(targets)
    }

    fn current(&self, app: &App) -> bool {
        self.tab == app.tabs.id()
            && self.sub == app.sub
            && Some(&self.prefix) == app.canvas.prefix.as_ref()
    }

    fn visible(&self) -> &[Row] {
        if self.nested {
            &self.rows
        } else {
            &self.rows[..self.local]
        }
    }

    /// 收窄范围时撤销隐藏的勾选，再展开也不应悄悄恢复额外的写文件任务。
    pub(super) fn include_nested(&mut self, include: bool) {
        self.nested = include;
        if !include {
            for row in &mut self.rows[self.local..] {
                row.chosen = false;
            }
        }
        self.error.clear();
    }

    fn choose(&mut self, all: bool) {
        let count = self.visible().len();
        for row in &mut self.rows[..count] {
            // 批量勾选始终只含可直接编译项。需要手动选页的输出必须单独勾选。
            row.chosen = all && row.result.as_ref().is_ok_and(|p| p.pages.is_empty());
        }
        self.error.clear();
    }

    pub(super) fn ready(&self) -> usize {
        self.visible()
            .iter()
            .filter(|r| r.result.as_ref().is_ok_and(|p| p.pages.is_empty()))
            .count()
    }
}

impl App {
    pub(super) fn branch_check_button(&mut self, ui: &mut Ui) {
        if ui
            .add_enabled(self.catalog.is_object(), Button::new("检查输出分支…"))
            .on_disabled_hover_text("请连接后端或打开离线节点目录")
            .on_hover_text("检查当前画布与子图实例的输出，不执行工作流")
            .clicked()
        {
            if let Err(e) = self.check_branches() {
                self.status = e.to_string();
            }
            ui.close();
        }
    }

    /// 目录只用来识别输出。插件缺失时无法推断其输出标志，另列缺失类型，
    /// 避免把“已识别的输出可编译”误解为“全图完整”。
    pub(crate) fn check_branches(&mut self) -> Result<()> {
        ensure!(self.catalog.is_object(), "请连接后端或打开离线目录");
        let prefix = self
            .canvas
            .prefix
            .clone()
            .context("请从底栏「子图」选择具体实例")?;
        let plan = crate::switches::Plan::read(&self.doc)?;
        let listing = instances::listing_from(&self.doc, self.sub, &prefix, |n, path| {
            prompt::included(
                text(&n["type"]),
                &self.catalog,
                plan.mode(n, || path.to_owned()),
            )
        });
        // 先按定义筛选输出，只有真实实例才做编译。共享定义中的普通节点
        // 不必按实例重复扫描，禁用和旁路则必须按完整路径判断。
        let candidates = |sub| {
            list(&graph(&self.doc, sub)["nodes"])
                .iter()
                .enumerate()
                .filter(|(_, n)| self.catalog[text(&n["type"])]["output_node"] == true)
                .collect::<Vec<_>>()
        };
        let mut rows = Vec::new();
        let append = |rows: &mut Vec<Row>,
                      sub,
                      scope: &str,
                      mut heading: Option<String>,
                      nodes: &[(usize, &V)]| {
            for &(index, n) in nodes {
                let class = text(&n["type"]);
                let leaf = key(&n["id"]);
                let id = format!("{scope}{leaf}");
                if !prompt::included(class, &self.catalog, plan.mode(n, || id.clone())) {
                    continue;
                }
                let address = (sub, index);
                let check = || -> Result<prompt::BranchPlan> {
                    ensure!(
                        !leaf.contains(':')
                            && execution::output_address(&self.doc, &id)? == address,
                        "输出路径无效或重复"
                    );
                    prompt::plan_outputs(
                        &self.doc,
                        &self.catalog,
                        std::slice::from_ref(&id),
                        self.sub.is_none(),
                    )
                };
                rows.push(Row {
                    address,
                    heading: heading.take(),
                    result: check(),
                    label: format!("#{id} · {}", title(n, &self.catalog[class])),
                    id,
                    chosen: false,
                });
            }
        };
        append(&mut rows, self.sub, &prefix, None, &candidates(self.sub));
        let local = rows.len();
        for (sub, paths) in listing
            .by_def
            .iter()
            .enumerate()
            .filter(|(_, paths)| !paths.is_empty())
        {
            let nodes = candidates(Some(sub));
            for item in paths {
                let heading = format!("子图 #{}  {}", item.path, item.title);
                append(
                    &mut rows,
                    Some(sub),
                    &format!("{}:", item.path),
                    Some(heading),
                    &nodes,
                );
            }
        }
        let missing = self
            .report()
            .missing
            .iter()
            .cloned()
            .collect::<Vec<_>>()
            .join("、");
        self.branch_check = Some(Dialog {
            tab: self.tabs.id(),
            sub: self.sub,
            prefix,
            local,
            nested: true,
            limited: listing.limited,
            rows,
            missing,
            error: String::new(),
            frames: 0,
        });
        Ok(())
    }

    pub(super) fn verify_branch_check(&self) -> Result<()> {
        if let Some(d) = &self.branch_check {
            ensure!(d.frames > 0 && d.current(self), "输出检查未绘制");
            println!(
                "branch_check outputs={} compilable={} selected={} frames={}",
                d.visible().len(),
                d.ready(),
                d.visible().iter().filter(|r| r.chosen).count(),
                d.frames
            );
        }
        Ok(())
    }

    /// 勾选与画布选区彼此独立。定位和取消都不会运行，离线时仍可查看失败原因。
    pub(super) fn branch_window(&mut self, ctx: &egui::Context) {
        let Some(mut d) = self.branch_check.take() else {
            return;
        };
        if !d.current(self) {
            return;
        }
        let (mut close, mut run, mut focus, mut find, mut preview) =
            (false, false, None, false, false);
        let modal = egui::Modal::new(egui::Id::unique("branch-check")).show(ctx, |ui| {
            d.frames += 1;
            ui.set_width((ctx.content_rect().width() - 54.).clamp(290., 610.));
            ui.heading("检查输出分支");
            if d.local < d.rows.len() {
                let mut nested = d.nested;
                let label = format!("包含子图实例中的 {} 个输出", d.rows.len() - d.local);
                if ui.checkbox(&mut nested, label).changed() {
                    d.include_nested(nested);
                }
            }
            let ready = d.ready();
            let shown = d.visible().len();
            ui.label(format!(
                "已识别 {shown} 个启用的输出，{ready} 个通过本地编译。"
            ));
            ui.separator();
            egui::ScrollArea::vertical()
                // 留出标题、范围和底部操作栏，低矮窗口仍可滚动到最后一条诊断。
                .max_height((ctx.content_rect().height() - 260.).clamp(90., 520.))
                .show(ui, |ui| {
                    if !d.missing.is_empty() {
                        ui.colored_label(
                            C::LIGHT_YELLOW,
                            format!("工作流缺少节点类型 · {}", d.missing),
                        );
                        find = ui.button("查找缺失节点").clicked();
                        ui.separator();
                    }
                    if d.limited {
                        ui.colored_label(
                            C::LIGHT_YELLOW,
                            "部分实例路径过多、过深或无效，未列出全部输出。",
                        );
                    }
                    if shown == 0 {
                        ui.weak("当前范围内没有已识别的输出，可给现有端口接上预览。");
                    }
                    for (i, row) in d.rows[..shown].iter_mut().enumerate() {
                        ui.push_id(i, |ui| {
                            if let Some(heading) = &row.heading {
                                if i > 0 {
                                    ui.separator();
                                }
                                ui.colored_label(BLUE, RichText::new(heading).strong());
                            }
                            ui.horizontal(|ui| {
                                if ui.small_button("定位").clicked() {
                                    focus = Some((i, false));
                                }
                                if ui
                                    .add_enabled(
                                        row.result.is_ok(),
                                        egui::Checkbox::new(&mut row.chosen, &row.label),
                                    )
                                    .changed()
                                {
                                    d.error.clear();
                                }
                            });
                            ui.indent("detail", |ui| match &row.result {
                                Ok(plan) if !plan.pages.is_empty() => {
                                    ui.colored_label(
                                        C::LIGHT_YELLOW,
                                        format!(
                                            "待确认 {} 个图库 · 勾选后运行将先核对候选页",
                                            plan.pages.len()
                                        ),
                                    );
                                }
                                Ok(plan) => {
                                    let count = plan.nodes;
                                    ui.colored_label(
                                        C::LIGHT_GREEN,
                                        format!("可编译 · 执行图含 {count} 个节点"),
                                    );
                                }
                                Err(error) => {
                                    ui.horizontal_wrapped(|ui| {
                                        ui.colored_label(C::LIGHT_YELLOW, format!("{error:#}"));
                                        if let Some(issue) =
                                            error.downcast_ref::<crate::issues::Issue>()
                                            && !issue.path.is_empty()
                                            && !issue.class.is_empty()
                                            && ui
                                                .small_button(format!("定位错误 #{}", issue.path))
                                                .clicked()
                                        {
                                            focus = Some((i, true));
                                        }
                                    });
                                }
                            });
                            ui.add_space(6.);
                        });
                    }
                });
            ui.separator();
            if self.reconnect.is_some() {
                ui.weak("离线检查 · 连接后端后才可运行");
            } else {
                ui.weak("运行会提交所选分支及上游，可能写入文件。模型、输入与插件由后端校验。");
            }
            ui.horizontal_wrapped(|ui| {
                if ui
                    .add_enabled(ready > 0, Button::new("全选可编译项"))
                    .clicked()
                {
                    d.choose(true);
                }
                if ui.button("清空").clicked() {
                    d.choose(false);
                }
                preview = ui.button("接入预览…").clicked();
                close = ui.button("关闭").clicked();
                let count = d.visible().iter().filter(|r| r.chosen).count();
                let pending = d
                    .visible()
                    .iter()
                    .any(|r| r.chosen && r.result.as_ref().is_ok_and(|p| !p.pages.is_empty()));
                let action = if pending { "核对图库" } else { "运行" };
                run = ui
                    .add_enabled(
                        count > 0 && !self.busy && self.reconnect.is_none(),
                        Button::new(format!("{action} {count} 项 × {} 次", self.repeats)),
                    )
                    .clicked();
            });
            if !d.error.is_empty() {
                ui.colored_label(C::LIGHT_YELLOW, &d.error);
            }
        });
        if close || modal.should_close() {
            return;
        }
        if let Some((i, fault)) = focus {
            let row = &d.rows[i];
            let result = if fault {
                row.result
                    .as_ref()
                    .err()
                    .and_then(|e| e.downcast_ref::<crate::issues::Issue>())
                    .context("分支诊断已失效")
                    .and_then(|issue| self.focus_issue(ctx, issue))
            } else {
                execution::output_address(&self.doc, &row.id).and_then(|address| {
                    ensure!(address == row.address, "输出已变更，请重新检查");
                    self.focus_execution(ctx, &row.id)
                })
            };
            match result {
                Ok(()) => return,
                Err(e) => d.error = e.to_string(),
            }
        }
        if find {
            self.find_missing();
            return;
        }
        if preview {
            self.choose_previews(false);
            return;
        }
        if run {
            match d.targets(self) {
                Ok(ids) => {
                    self.enqueue_targets(false, ids);
                    return;
                }
                Err(e) => d.error = format!("{e:#}"),
            }
        }
        self.branch_check = Some(d);
    }
}

#[cfg(test)]
impl Dialog {
    /// 界面与只读遍历共用选择与组合校验。失败项永远不能成为运行目标。
    pub(super) fn checked_group(&mut self, app: &App) -> Result<Vec<String>> {
        self.choose(true);
        self.targets(app)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn partial_check_respects_instance_mode_and_invalidates_on_edit() -> Result<()> {
        let mut a = App::new(
            json!({
                "nodes":[{"id":1,"type":"box","mode":2},{"id":2,"type":"box"}],
                "definitions":{"subgraphs":[{"id":"box","nodes":[
                    {"id":4,"type":"Sink"},{"id":5,"type":"Sink","mode":4}
                ]}]}
            }),
            None,
            String::new(),
        );
        a.catalog = json!({"Sink":{"output_node":true}});
        a.sub = Some(0);
        a.canvas.prefix = None;
        assert!(a.check_branches().is_err());
        a.canvas.prefix = Some("1:".into());
        a.check_branches()?;
        let mut d = a.branch_check.take().unwrap();
        assert_eq!(d.rows.len(), 1);
        assert_eq!(d.ready(), 0);
        assert!(d.checked_group(&a).is_err());
        a.canvas.prefix = Some("2:".into());
        a.check_branches()?;
        let mut d = a.branch_check.take().unwrap();
        assert!(d.targets(&a).is_err());
        assert_eq!(d.checked_group(&a)?, ["2:4"]);
        a.canvas.prefix = Some("1:".into());
        assert!(d.targets(&a).is_err());
        a.check_branches()?;
        a.edit()["nodes"][0]["mode"] = json!(2);
        assert!(a.branch_check.is_none());
        Ok(())
    }

    #[test]
    fn partial_check_nested_instance_paths_and_scope() -> Result<()> {
        let ctx = egui::Context::default();
        let raw = parse(include_str!("../../examples/instances.json"))?;
        let (doc, _) = crate::subgraph::pack(&raw, Some(0), &[0, 1], &Default::default())?;
        let mut a = App::new(doc.clone(), None, String::new());
        a.catalog = serde_json::from_str(include_str!("../../scripts/compat/branch-catalog.json"))?;
        // 离线六节点目录刻意缺少镜像插件，此处补足它以独立验证两条路径。
        a.catalog["ImageFlip"] = json!({});
        a.check_branches()?;
        let mut d = a.branch_check.take().unwrap();
        assert_eq!((d.local, d.ready()), (0, 4));
        let ids = d.checked_group(&a)?;
        let inner = ids
            .iter()
            .find(|s| s.starts_with("11:") && s.ends_with(":6"))
            .unwrap();
        assert_eq!(inner.matches(':').count(), 2);
        // 同级实例共享节点下标。定位第二份中的深层输出时，Esc 只退回第二份。
        a.focus_execution(&ctx, inner)?;
        assert_eq!(a.parents.len(), 2);
        assert!(
            a.canvas
                .prefix
                .as_ref()
                .is_some_and(|p| inner.starts_with(p))
        );
        a.back();
        assert_eq!(a.canvas.prefix.as_deref(), Some("11:"));
        assert!(d.targets(&a).is_err());
        a.check_branches()?;
        let mut d = a.branch_check.take().unwrap();
        assert_eq!((d.local, d.ready()), (1, 2));
        assert!(d.checked_group(&a)?.iter().all(|id| id.starts_with("11:")));
        d.include_nested(false);
        assert_eq!(d.targets(&a)?, ["11:9"]);
        d.include_nested(true);
        assert_eq!(d.targets(&a)?, ["11:9"]);
        a.back();
        assert!(a.doc == doc && a.undo.is_empty() && !a.working());
        Ok(())
    }

    #[test]
    fn partial_check_click_error_in_second_instance() -> Result<()> {
        use super::super::output_tests::click;
        let ctx = egui::Context::default();
        let doc = parse(include_str!("../../examples/instances.json"))?;
        let mut a = App::new(doc.clone(), None, String::new());
        a.use_snapshot(serde_json::from_str(include_str!(
            "../../scripts/compat/branch-catalog.json"
        ))?)?;
        a.check_branches()?;
        let d = a.branch_check.as_ref().unwrap();
        assert_eq!((d.local, d.rows.len(), d.ready()), (0, 4, 2));
        click(&ctx, &mut a, "全选可编译项");
        click(&ctx, &mut a, "包含子图实例");
        assert!(a.branch_check.as_ref().unwrap().visible().is_empty());
        click(&ctx, &mut a, "包含子图实例");
        assert!(
            a.branch_check
                .as_ref()
                .unwrap()
                .rows
                .iter()
                .all(|r| !r.chosen)
        );
        click(&ctx, &mut a, "定位错误 #11:8");
        assert!(a.branch_check.is_none() && a.inspector);
        assert_eq!(a.canvas.prefix.as_deref(), Some("11:"));
        assert_eq!(a.g()["nodes"][a.canvas.selected[0]]["id"], 8);
        assert!(a.doc == doc && !a.working() && a.undo.is_empty());
        a.back();
        assert!(a.sub.is_none());
        Ok(())
    }

    #[test]
    fn partial_check_disabled_parent_ambiguous_id_and_cycle() -> Result<()> {
        let mut a = App::new(
            json!({"nodes":[
                {"id":1,"type":"box","mode":2},{"id":2,"type":"box","mode":4},
                {"id":3,"type":"box"},{"id":4,"type":"Sink"},
                {"id":5,"type":"Sink"},{"id":5,"type":"Sink"}
            ],"definitions":{"subgraphs":[
                {"id":"box","nodes":[{"id":4,"type":"Sink"},{"id":7,"type":"box"}]},
                {"id":"unused","nodes":[{"id":6,"type":"Sink"}]}
            ]}}),
            None,
            String::new(),
        );
        a.catalog = json!({"Sink":{"output_node":true}});
        a.check_branches()?;
        let mut d = a.branch_check.take().unwrap();
        assert!(d.limited);
        assert_eq!(d.checked_group(&a)?, ["4", "3:4"]);
        // 即使调用方绕开了正常编辑时的失效处理，也不能重用已断裂的实例链。
        a.doc["nodes"][2]["id"] = json!(99);
        assert!(d.targets(&a).is_err());
        Ok(())
    }

    #[test]
    fn partial_check_offline_never_submits_or_reuses_a_stale_catalog() -> Result<()> {
        let mut a = App::branch_example()?;
        a.reconnect = Some(std::mem::take(&mut a.base));
        a.catalog =
            json!({"PreviewImage":{"output_node":true,"input":{"required":{"images":["IMAGE"]}}}});
        a.check_branches()?;
        let d = a.branch_check.as_ref().unwrap();
        assert_eq!(d.rows.len(), 2);
        assert!(d.missing.contains("ImageFlip"));
        assert_eq!(d.ready(), 0);
        assert!(d.rows.iter().all(|r| !r.chosen));
        a.event(&egui::Context::default(), Event::Catalog(json!({})));
        assert!(a.branch_check.is_none() && !a.working() && a.undo.is_empty() && a.runs.is_empty());
        Ok(())
    }
}

//! 输出分支操作。接上预览只改编辑中的副本，执行必须由用户另行触发。
use super::*;

impl App {
    /// 输出 ID 包含完整实例路径。从定义列表进入的共享子图没有唯一实例，
    /// 需要用户选择实例或从父图进入。不能默认选择第一份，或空选时退回运行全部。
    pub(super) fn run_selected(&mut self) -> Result<()> {
        self.require_server()?;
        ensure!(!self.busy, "请等待当前请求完成");
        let ids = self
            .canvas
            .selected
            .iter()
            .map(|&i| {
                let node = &self.g()["nodes"][i];
                ensure!(!node["id"].is_null(), "选中节点已不存在");
                self.canvas
                    .output_key(node)
                    .context("请从底栏「子图」选择具体实例")
            })
            .collect::<Result<Vec<_>>>()?;
        ensure!(!ids.is_empty(), "请先选择输出节点");
        self.enqueue_targets(false, ids);
        Ok(())
    }

    /// 画布右键加一个预览与对话框批量加预览共用一次性提交路径。
    pub(super) fn add_preview(&mut self, index: usize, port: usize) -> Result<()> {
        self.attach_previews(&[(index, port)], false)
    }
}

/// 数据类型决定完整链路，声明、连线和端口仍以当前服务为准。
pub(super) fn preview_chain(kind: &str, catalog: &V) -> &'static [(&'static str, &'static str)] {
    match kind {
        "IMAGE" => &[("PreviewImage", "images")],
        "MASK" => &[("MaskToImage", "mask"), ("PreviewImage", "images")],
        "AUDIO" => &[("PreviewAudio", "audio")],
        // 该原生输出把未经剪辑的视频送到临时预览目录，不调用 SaveVideo。
        "VIDEO" if crate::video_edit::preview(catalog) => &[(crate::video_edit::TRIM, "video")],
        _ => &[("PreviewAny", "source")],
    }
}

/// 新预览和恢复旧稿生成的便签共用避让规则。调用者先给定目标位置，
/// 保持横坐标，只向下移动。按节点边界跳过，异常巨大节点不会导致长循环。
pub(super) fn avoid_overlap(g: &V, node: &mut V) -> Result<()> {
    let bounds = crate::canvas::bounds(node);
    let mut occupied: Vec<_> = list(&g["nodes"])
        .iter()
        .map(crate::canvas::bounds)
        .filter(|r| r.left() < bounds.right() + 24. && r.right() > bounds.left() - 24.)
        .collect();
    occupied.sort_by(|a, b| a.top().total_cmp(&b.top()));
    let mut y = bounds.top();
    for rect in occupied {
        if rect.bottom() + 24. > y && rect.top() < y + bounds.height() + 24. {
            y = rect.bottom() + 24.;
        }
    }
    ensure!(
        y.is_finite() && bounds.left().is_finite(),
        "节点坐标超出范围"
    );
    node["pos"][1] = json!(y + 30.);
    Ok(())
}

/// 只在调用者的副本里插入节点，返回最后的预览节点下标。
/// 沿用同一副本做碰撞检测，新加的各组预览不会相互覆盖。
pub(super) fn append_preview(g: &mut V, catalog: &V, index: usize, port: usize) -> Result<usize> {
    let kind = g["nodes"][index]["outputs"][port]["type"]
        .as_str()
        .context("输出端口不存在")?;
    let chain = preview_chain(kind, catalog);
    let mut from = (index, port);
    for &(class, field) in chain {
        let meta = &catalog[class];
        ensure!(meta.is_object(), "请连接后端并确认已安装 {class}");
        let parent = crate::canvas::bounds(&g["nodes"][from.0]);
        let mut node = prompt::create(class, meta, [parent.right() + 80., parent.top() + 30.]);
        avoid_overlap(g, &mut node)?;
        let slot = list(&node["inputs"])
            .iter()
            .position(|p| p["name"] == field)
            .with_context(|| format!("{class} 没有 {field} 输入口"))?;
        let to = insert(g, node)?;
        connect(g, from, (to, slot))?;
        from = (to, 0);
    }
    Ok(from.0)
}

impl App {
    /// 在大图上直接按输出选择，省去查找远端节点。入口显式标明会提交，
    /// 未连接时仍可用画布右键，异步读取真实目录后才会校验和入队。
    pub(super) fn branch_menu(&mut self, ui: &mut Ui) {
        ui.menu_button("分支", |ui| {
            if ui
                .add_enabled(
                    self.reconnect.is_none() && !self.busy && !self.canvas.selected.is_empty(),
                    Button::new("只运行选中的输出"),
                )
                .clicked()
            {
                if let Err(e) = self.run_selected() {
                    self.status = e.to_string();
                }
                ui.close();
            }
            if !self.catalog.is_object() {
                ui.label("连接后端后显示本图的输出列表");
                return;
            }
            self.branch_check_button(ui);
            if ui.button("为多个端口接上预览…").clicked() {
                self.choose_previews(false);
                ui.close();
            }
            if self.reconnect.is_some() {
                ui.label("离线时可检查分支或接上预览");
                return;
            }
            if self.canvas.prefix.is_none() {
                ui.label("请从底栏「子图」选择具体实例");
                return;
            }
            ui.separator();
            ui.weak(format!("单击运行该输出及上游依赖 · {} 次", self.repeats));
            let mut target = None;
            egui::ScrollArea::vertical()
                .max_height(320.)
                .show(ui, |ui| {
                    for n in list(&self.g()["nodes"]) {
                        let meta = &self.catalog[text(&n["type"])];
                        if meta["output_node"] != true || matches!(n["mode"].as_i64(), Some(2 | 4))
                        {
                            continue;
                        }
                        if let Some(id) = self.canvas.output_key(n)
                            && ui
                                .add_enabled(
                                    !self.busy,
                                    Button::new(format!("运行 #{id} · {}", title(n, meta))),
                                )
                                .clicked()
                        {
                            target = Some(id);
                            ui.close();
                        }
                    }
                });
            if let Some(id) = target {
                self.enqueue_targets(false, vec![id]);
            }
        });
    }

    /// 只用于固定隔离示例。先跑反相、再跑镜像，确认画布同时保留两路结果。
    pub(crate) fn branch_example() -> Result<Self> {
        let mut app = Self::new(
            parse(include_str!("../../examples/branches.json"))?,
            None,
            "http://127.0.0.1:18189".into(),
        );
        app.branch_probe = true;
        Ok(app)
    }
    pub(super) fn next_branch(&mut self) -> Result<()> {
        if self.working() || self.serial >= 2 {
            return Ok(());
        }
        if self.serial == 1 && !self.gallery.nodes.contains_key("6") {
            return Ok(());
        }
        let id = if self.serial == 0 { 6 } else { 9 };
        self.canvas.selected = vec![
            list(&self.doc["nodes"])
                .iter()
                .position(|n| n["id"] == id)
                .context("示例缺少输出")?,
        ];
        self.run_selected()
    }
    pub(super) fn verify_branches(&self) -> Result<()> {
        ensure!(
            !self.working()
                && self.serial == 2
                && self.last_output == 2
                && ["6", "9"]
                    .iter()
                    .all(|id| self
                        .gallery
                        .nodes
                        .get(*id)
                        .is_some_and(|frames| frames.len() == 1
                            && frames[0].thumb.resolution() == [768, 512])),
            "分支示例未完成 · {}",
            self.status
        );
        println!("partial_window outputs=6,9 retained=2 size=768x512");
        Ok(())
    }
    pub(crate) fn branch_snapshot(&mut self, ctx: &egui::Context) -> Result<()> {
        for _ in 0..2 {
            self.next_branch()?;
            while self.working() {
                let event = self.rx.recv_timeout(Duration::from_secs(30))?;
                self.event(ctx, event);
            }
        }
        self.verify_branches()
    }
}

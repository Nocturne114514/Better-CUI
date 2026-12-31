//! 后端工作流侧栏。浏览状态属于窗口，保存目标属于单个标签页。
//! 列表请求可随侧栏关闭丢弃，读写文档则在主线程确认所属标签后再提交状态。
use super::*;
use anyhow::bail;
use std::sync::mpsc::{self, TryRecvError};
mod client;
mod icons;
mod profiles;
pub(super) use client::{NodeStars, Profile, blueprints, node_stars};
use std::collections::HashSet;
#[cfg(test)]
mod tests;

pub(super) struct Remote {
    pub base: String,
    pub name: String,
    pub profile: Profile,
    // 旧代理控件可能在打开时由 prepare 升级。此时 saved 已不是服务器上的原文。
    original: Option<V>,
}
impl Remote {
    pub fn title(&self) -> &str {
        self.name.rsplit('/').next().unwrap_or(&self.name)
    }
}
enum Reply {
    List(client::Listing),
    Created(Profile),
    Stars(HashSet<String>),
    Open(V, String, Option<V>),
    Saved(V, String),
}
struct Pending {
    base: String,
    owner: String,
    // 列表没有目标文档，不占用 busy，也不能解除其他网络操作的 busy。
    tab: Option<u64>,
    rx: Receiver<Result<Reply>>,
}
#[derive(Default)]
pub(super) struct Library {
    pub open: bool,
    pub(super) profile: Profile,
    users: Option<Vec<Profile>>,
    creating: Option<String>,
    ready: bool,
    favorites: HashSet<String>,
    only_stars: bool,
    star_error: Option<String>,
    entries: Vec<client::Entry>,
    rows: Vec<Row>,
    folder: String,
    query: String,
    recent: bool,
    pending: Option<Pending>,
    error: String,
    draft: Option<(u64, String)>,
    close_after: bool,
    // 诊断窗口按可见行计数，不能把下载到的文件总数误报为实际绘制结果。
    rendered: usize,
    probe_step: usize,
}
enum Row {
    Folder(String, usize),
    File(usize),
}
fn request(
    base: &str,
    profile: &Profile,
    tab: Option<u64>,
    work: impl FnOnce(&str, &Profile) -> Result<Reply> + Send + 'static,
) -> Pending {
    let (tx, rx) = mpsc::channel();
    let server = base.to_owned();
    let scope = profile.clone();
    std::thread::spawn(move || {
        let _ = tx.send(work(&server, &scope));
    });
    Pending {
        base: base.into(),
        owner: profile.id.clone(),
        tab,
        rx,
    }
}

impl Library {
    pub(super) fn writing(&self) -> bool {
        self.pending.as_ref().is_some_and(|p| p.tab.is_some())
    }
    /// 只在名字、筛选或目录变化时生成索引。绘制只访问可见行，
    /// 子目录搜索使用完整相对路径以区分同名文件。
    fn rebuild(&mut self) {
        let mut dirs = BTreeMap::<String, usize>::new();
        let mut files = vec![];
        let q = self.query.trim().to_lowercase();
        for (i, entry) in self.entries.iter().enumerate() {
            if self.only_stars && !self.favorites.contains(&entry.name) {
                continue;
            }
            let Some(local) =
                entry
                    .name
                    .strip_prefix(if self.only_stars { "" } else { &self.folder })
            else {
                continue;
            };
            if q.is_empty() && !self.only_stars {
                if let Some((folder, _)) = local.split_once('/') {
                    *dirs.entry(folder.to_owned()).or_default() += 1;
                    continue;
                }
            } else {
                let folded = local.to_lowercase();
                if !q.split_whitespace().all(|term| folded.contains(term)) {
                    continue;
                }
            }
            files.push(i);
        }
        files.sort_by_cached_key(|&i| {
            let e = &self.entries[i];
            (
                std::cmp::Reverse(if self.recent { e.modified } else { 0 }),
                e.name.to_lowercase(),
            )
        });
        self.rows = dirs
            .into_iter()
            .map(|(s, count)| Row::Folder(s, count))
            .chain(files.into_iter().map(Row::File))
            .collect();
    }
    fn refresh(&mut self, base: &str) {
        if self.pending.is_none() {
            self.error.clear();
            self.pending = Some(request(base, &self.profile, None, |b, user| {
                Ok(Reply::List(client::listing(b, &user.id)?))
            }));
        }
    }
    fn parent(&mut self) {
        self.folder = self
            .folder
            .trim_end_matches('/')
            .rsplit_once('/')
            .map(|(p, _)| format!("{p}/"))
            .unwrap_or_default();
        self.query.clear();
        self.rebuild();
    }
    pub(super) fn hide(&mut self) {
        // 不保留已关闭列表中的文件名。写入尚未完成时保留接收端及保存回执。
        if self.pending.as_ref().is_some_and(|p| p.tab.is_some()) {
            self.open = false;
        } else {
            // 保留当前选择，便于关闭侧栏后继续用 Ctrl+S。切换服务器会重置整个 Library。
            *self = Self {
                profile: std::mem::take(&mut self.profile),
                ..Default::default()
            };
        }
    }
}

impl App {
    pub(super) fn toggle_library(&mut self) {
        if self.library.open {
            self.library.hide();
        } else if !self.block_offline() {
            self.node_library.hide();
            self.models.cancel_drag();
            self.models.open = false;
            self.library.open = true;
            self.library.refresh(&self.base);
        }
    }

    fn library_open(&mut self, name: String) -> Result<()> {
        self.require_server()?;
        ensure!(
            !self.busy && self.library.pending.is_none(),
            "请等待当前请求完成"
        );
        ensure!(self.library.ready, "请先选择工作流用户");
        if let Some(i) = self.existing_remote(&self.base, &name) {
            return self.activate(i);
        }
        self.library.error.clear();
        self.busy = true;
        self.status = "正在读取后端工作流…".into();
        let need_catalog = !self.catalog.is_object();
        self.library.pending = Some(request(
            &self.base,
            &self.library.profile,
            Some(self.tabs.id()),
            move |base, profile| {
                let data = client::load(base, &name, profile)?;
                // 打开普通画布只取选中的文件。API 图没有端口声明，在同一后端
                // 按需补取节点目录，不依赖用户提前点过“连接后端”。
                let catalog = if need_catalog && crate::api_import::is_api(&data) {
                    Some(backend::catalog(base)?)
                } else {
                    None
                };
                Ok(Reply::Open(data, name, catalog))
            },
        ));
        Ok(())
    }
    /// 只有来自同一后端的原生画布允许原位保存。另存到后端始终新建，
    /// 未收到成功回执前不修改路径、撤销历史或上次保存的文档。
    pub(super) fn library_save(&mut self, create: Option<String>, close_after: bool) -> Result<()> {
        self.require_server()?;
        ensure!(!self.busy, "请等待当前请求完成");
        let (name, original) = if let Some(name) = create {
            ensure!(self.library.ready, "请先选择工作流用户");
            let name = name.trim();
            ensure!(
                !name.is_empty() && !name.ends_with('/'),
                "请输入工作流文件名"
            );
            let name = if name.to_ascii_lowercase().ends_with(".json") {
                name.to_owned()
            } else {
                format!("{name}.json")
            };
            ensure!(
                client::valid(&name),
                "请输入有效的相对路径，例如 角色/草图.json"
            );
            ensure!(
                self.existing_remote(&self.base, &name).is_none(),
                "同名工作流已打开，请另选名称"
            );
            (name, None)
        } else {
            let remote = self.remote.as_ref().context("没有后端保存目标")?;
            ensure!(
                self.base == remote.base,
                "后端地址已变化，请切回原服务或另存"
            );
            ensure!(
                remote.profile.id == self.library.profile.id,
                "此标签属于其他用户，请切回来源用户或另存"
            );
            (
                remote.name.clone(),
                Some(remote.original.as_ref().unwrap_or(&self.saved).clone()),
            )
        };
        let doc = self.doc.clone();
        self.library.error.clear();
        self.library.close_after = close_after;
        self.busy = true;
        self.status = "正在保存到后端…".into();
        // 读取列表不拥有 busy，Ctrl+S 可替换它，落后的列表结果也就不会覆盖新状态。
        self.library.pending = Some(request(
            &self.base,
            &self.library.profile,
            Some(self.tabs.id()),
            move |base, profile| {
                client::store(base, &name, &doc, original.as_ref(), profile)?;
                Ok(Reply::Saved(doc, name))
            },
        ));
        Ok(())
    }
    pub(super) fn library_error(&mut self, e: anyhow::Error) {
        self.status = format!("工作流库 · {e:#}");
        self.library.error = self.status.clone();
    }
    pub(super) fn poll_library(&mut self, ctx: &egui::Context) {
        let Some(p) = self.library.pending.as_ref() else {
            return;
        };
        let reply = match p.rx.try_recv() {
            Ok(result) => result,
            Err(TryRecvError::Empty) => {
                ctx.request_repaint_after(Duration::from_millis(35));
                return;
            }
            Err(TryRecvError::Disconnected) => Err(anyhow::anyhow!("工作流请求意外结束")),
        };
        let p = self.library.pending.take().unwrap();
        // 列表刷新失败后旧用户名和路径可能属于已移除的账户。保留当前
        // 所选 ID 供重试与保存前复核，但不展示旧列表或允许据此另存。
        if p.tab.is_none()
            && reply.is_err()
            && p.base == self.base
            && p.owner == self.library.profile.id
        {
            self.library.hide();
            self.library.open = true;
        }
        if p.tab.is_some() {
            self.busy = false;
        }
        let close = std::mem::take(&mut self.library.close_after);
        if p.base != self.base
            || p.owner != self.library.profile.id
            || p.tab.is_some_and(|id| id != self.tabs.id())
        {
            return;
        }
        if let Err(e) = reply.and_then(|r| self.library_apply(ctx, r, close)) {
            self.library_error(e);
        }
        if !self.library.open {
            self.library.hide();
        }
        ctx.request_repaint();
    }
    fn library_apply(&mut self, ctx: &egui::Context, r: Reply, close: bool) -> Result<()> {
        match r {
            Reply::List(listing) => self.library.install(listing),
            Reply::Created(profile) => {
                self.library.select(&self.base, profile);
                self.status = "后端工作流用户已创建".into();
            }
            Reply::Stars(stars) => {
                self.library.favorites = stars;
                self.library.rebuild();
                self.status = "工作流收藏已同步".into();
            }
            Reply::Open(data, name, catalog) => {
                if self.mask.is_some() || self.director.is_some() || self.story.is_some() {
                    bail!("请先结束当前编辑再打开工作流");
                }
                if crate::api_import::is_api(&data) {
                    // API 节点表缺失布局，不能让 Ctrl+S 把原件换成画布格式。
                    let doc = crate::api_import::restore(
                        &data,
                        catalog.as_ref().unwrap_or(&self.catalog),
                    )?;
                    if let Some(c) = catalog {
                        self.event(ctx, Event::Catalog(c));
                    }
                    self.add_document(doc, None);
                    self.mark_imported(None);
                } else {
                    let doc = validate(data)?;
                    self.add_document(doc.clone(), None);
                    self.remote = Some(Remote {
                        profile: self.library.profile.clone(),
                        base: self.base.clone(),
                        name,
                        original: (self.doc != doc).then_some(doc),
                    });
                }
            }
            Reply::Saved(doc, name) => {
                self.path = None;
                self.remote = Some(Remote {
                    profile: self.library.profile.clone(),
                    base: self.base.clone(),
                    name,
                    original: None,
                });
                self.library.draft = None;
                if let Some(inline) = &mut self.inline {
                    inline.grouped = false;
                }
                // 网络请求期间仍允许编辑。只把提交时的快照标为已保存，
                // 关闭标签前再次比对，不能吞掉等待回执时的键盘输入。
                self.saved = doc;
                let changed = self.doc != self.saved;
                self.dirty = Some(changed);
                self.status = if changed {
                    "已保存到后端 · 还有新修改"
                } else {
                    "已保存到后端"
                }
                .into();
                if self.library.open {
                    self.library.refresh(&self.base);
                }
                if close && !changed {
                    self.close_current();
                }
            }
        }
        Ok(())
    }
}

impl App {
    /// 截图与原生回放在首帧前只加载列表，避免把占位文字当成测量结果。
    pub(crate) fn show_workflows(
        &mut self,
        preload: bool,
        probe: bool,
        user: Option<String>,
    ) -> Result<()> {
        self.require_server()?;
        let selected = user.unwrap_or_default();
        if preload {
            let listing = client::listing(&self.base, &selected)?;
            ensure!(
                selected.is_empty() || selected == listing.profile.id,
                "指定的后端工作流用户不存在"
            );
            self.library.install(listing);
            ensure!(
                !probe || self.library.ready,
                "多用户服务测量请指定 --workflow-user ID"
            );
            self.library.open = true;
        } else {
            self.library.open = true;
            self.library.select(
                &self.base,
                Profile {
                    id: selected,
                    ..Default::default()
                },
            );
        }
        self.library_probe = probe;
        Ok(())
    }
    pub(super) fn animate_library(&mut self, seconds: f32) {
        if !self.library_probe {
            return;
        }
        let step = (seconds * 2.) as usize;
        if self.library.probe_step == step {
            return;
        }
        let lib = &mut self.library;
        lib.probe_step = step;
        lib.query.clear();
        lib.folder.clear();
        lib.recent = step % 4 == 3;
        match step % 4 {
            1 => lib.query = ".json".into(),
            2 => {
                if let Some((folder, _)) = lib.entries.iter().find_map(|e| e.name.split_once('/')) {
                    lib.folder = format!("{folder}/");
                }
            }
            _ => {}
        }
        lib.rebuild();
    }
    pub(super) fn verify_library(&self) -> Result<()> {
        if self.library_probe {
            ensure!(
                self.library.open
                    && !self.library.entries.is_empty()
                    && self.library.rendered > 1
                    && self.library.probe_step >= 4
                    && self.library.error.is_empty()
                    && self.serial == 0,
                "工作流列表未载入或出现意外提交"
            );
            println!(
                "library_files={} rows={} rows_painted={} transitions={} submitted=0",
                self.library.entries.len(),
                self.library.rows.len(),
                self.library.rendered,
                self.library.probe_step
            );
        }
        Ok(())
    }
    pub(super) fn library_panel(&mut self, ui: &mut Ui) {
        if !self.library.open {
            return;
        }
        let mut clicked = None;
        let mut action = None;
        let mut target = None;
        let mut hide = false;
        let mut save = false;
        let tab = self.tabs.id();
        let lib = &mut self.library;
        let current = self
            .remote
            .as_ref()
            .filter(|r| r.base == self.base && r.profile.id == lib.profile.id);
        // 切换标签不可以将一个页面拟定的保存名套在另一个工作流上。
        if lib.draft.as_ref().is_some_and(|(id, _)| *id != tab) {
            lib.draft = None;
        }
        Panel::left("workflow-library")
            .default_size(313.)
            .min_size(258.)
            .show(ui, |ui| {
                ui.add_space(7.);
                ui.horizontal(|ui| {
                    ui.label(RichText::new("工作流库").strong().size(17.));
                    ui.label(
                        RichText::new(format!("{} 份", lib.entries.len()))
                            .size(12.)
                            .weak(),
                    );
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        hide = ui.button("×").on_hover_text("关闭工作流库").clicked();
                        if ui
                            .add_enabled(lib.pending.is_none(), Button::new("刷新"))
                            .clicked()
                        {
                            lib.refresh(&self.base);
                        }
                    });
                });
                ui.add_space(5.);
                ui.add(egui::Label::new(RichText::new(&self.base).size(12.).weak()).truncate())
                    .on_hover_text("当前工作流服务 · workflows");
                ui.add_space(5.);
                if !lib.error.is_empty() {
                    ui.colored_label(C::LIGHT_YELLOW, &lib.error);
                }
                if lib.pending.is_some() {
                    ui.weak("正在访问工作流库…");
                }
                let enabled = !self.busy && lib.pending.is_none();
                action = lib.profile_controls(ui, enabled);
                if !lib.ready || lib.creating.is_some() {
                    return;
                }
                ui.add_space(4.);
                ui.horizontal(|ui| {
                    let w = (ui.available_width() - 63.).max(100.);
                    let mut changed = ui
                        .add(
                            egui::TextEdit::singleline(&mut lib.query)
                                .desired_width(w)
                                .hint_text("搜索当前目录和子目录"),
                        )
                        .changed();
                    if ui
                        .add_enabled(!lib.query.is_empty(), Button::new("清除"))
                        .on_hover_text("清除搜索")
                        .clicked()
                    {
                        lib.query.clear();
                        changed = true;
                    }
                    if changed {
                        lib.rebuild();
                    }
                });
                ui.horizontal(|ui| {
                    if ui
                        .add_enabled(
                            lib.star_error.is_none(),
                            Button::selectable(lib.only_stars, "收藏"),
                        )
                        .on_hover_text("只显示所有目录中已收藏的工作流")
                        .clicked()
                    {
                        lib.only_stars = !lib.only_stars;
                        lib.rebuild();
                    }
                    if !lib.only_stars && !lib.folder.is_empty() && ui.button("上级").clicked() {
                        lib.parent();
                    }
                    let path = if lib.only_stars {
                        "已收藏"
                    } else if lib.folder.is_empty() {
                        "全部工作流"
                    } else {
                        lib.folder.trim_end_matches('/')
                    };
                    ui.add_sized(
                        [(ui.available_width() - 91.).max(40.), 30.],
                        egui::Label::new(RichText::new(path).color(BLUE)).truncate(),
                    )
                    .on_hover_text(path);
                    if ui
                        .button(if lib.recent {
                            "最近修改"
                        } else {
                            "名称排序"
                        })
                        .on_hover_text("切换名称 / 最近修改排序")
                        .clicked()
                    {
                        lib.recent = !lib.recent;
                        lib.rebuild();
                    }
                });
                ui.separator();
                if let Some(msg) = &lib.star_error {
                    ui.colored_label(C::LIGHT_YELLOW, msg);
                }
                let mut new_folder = None;
                let reserve = if lib.draft.is_some() { 148. } else { 74. };
                let height = (ui.available_height() - reserve).max(60.);
                egui::ScrollArea::vertical()
                    .id_salt((
                        "workflow-files",
                        &lib.profile.id,
                        &lib.folder,
                        &lib.query,
                        lib.recent,
                        lib.only_stars,
                    ))
                    .max_height(height)
                    .auto_shrink([false, false])
                    .show_rows(ui, 32., lib.rows.len().max(1), |ui, range| {
                        if lib.rows.is_empty() {
                            if lib.pending.is_none() {
                                ui.weak(if !lib.query.is_empty() {
                                    "没有匹配的工作流"
                                } else {
                                    if lib.only_stars {
                                        "还没有收藏的工作流"
                                    } else {
                                        "当前目录暂无工作流"
                                    }
                                });
                            }
                            return;
                        }
                        if self.library_probe {
                            lib.rendered += range.len();
                        }
                        for i in range {
                            let (title, tip, active, folder) = match &lib.rows[i] {
                                Row::Folder(s, count) => (
                                    format!("      {s}   ({count})"),
                                    format!("进入目录 {s}"),
                                    false,
                                    true,
                                ),
                                Row::File(index) => {
                                    let item = &lib.entries[*index];
                                    let local = if lib.only_stars {
                                        &item.name
                                    } else {
                                        item.name.strip_prefix(&lib.folder).unwrap_or(&item.name)
                                    };
                                    let active = current.is_some_and(|r| r.name == item.name);
                                    let tip = format!(
                                        "{}\n{} 字节 · 打开到独立标签",
                                        item.name, item.size
                                    );
                                    (
                                        format!("      {}", &local[..local.len() - 5]),
                                        tip,
                                        active,
                                        false,
                                    )
                                }
                            };
                            ui.horizontal(|ui| {
                                let width = ui.available_width() - if folder { 0. } else { 40. };
                                // 按文件名左对齐，星标使用独立宽度。长标题只能在文件按钮内截断，
                                // 不得扩大横向布局挤掉收藏入口。
                                let size = vec2(width.max(40.), 32.);
                                let response = ui
                                    .allocate_ui_with_layout(
                                        size,
                                        Layout::top_down(Align::Min),
                                        |ui| {
                                            ui.add_enabled(
                                                enabled,
                                                Button::selectable(active, title)
                                                    .truncate()
                                                    .min_size(size),
                                            )
                                        },
                                    )
                                    .inner
                                    .on_hover_text(tip);
                                icons::paint(ui, &response, folder, active);
                                match &lib.rows[i] {
                                    Row::Folder(s, _) => {
                                        if response.clicked() {
                                            new_folder = Some(s.clone());
                                        }
                                    }
                                    Row::File(index) => {
                                        let name = &lib.entries[*index].name;
                                        if response.clicked() {
                                            clicked = Some(name.clone());
                                        }
                                        let starred = lib.favorites.contains(name);
                                        if icons::star(
                                            ui,
                                            starred,
                                            enabled && lib.star_error.is_none(),
                                        ) {
                                            action = Some(profiles::Action::Star(
                                                name.clone(),
                                                !starred,
                                            ));
                                        }
                                    }
                                }
                            });
                        }
                    });
                if let Some(s) = new_folder {
                    lib.folder.push_str(&s);
                    lib.folder.push('/');
                    lib.rebuild();
                }
                ui.separator();
                if let Some((_, name)) = &mut lib.draft {
                    ui.label("保存当前画布到后端");
                    ui.add(
                        egui::TextEdit::singleline(name)
                            .hint_text("子目录/工作流名称")
                            .desired_width(f32::INFINITY),
                    );
                    ui.weak("使用相对路径，新建文件不会覆盖已有工作流。");
                    let mut cancel = false;
                    ui.horizontal(|ui| {
                        if ui
                            .add_enabled(!self.busy, Button::new("确认新建"))
                            .clicked()
                        {
                            target = Some(name.clone());
                        }
                        cancel = ui.add_enabled(!self.busy, Button::new("取消")).clicked();
                    });
                    if cancel {
                        lib.draft = None;
                        lib.error.clear();
                    }
                } else {
                    ui.horizontal(|ui| {
                        if ui
                            .add_enabled(!self.busy, Button::new("另存到后端…"))
                            .clicked()
                        {
                            let name = current
                                .map(Remote::title)
                                .or_else(|| self.path.as_deref()?.file_name()?.to_str())
                                .unwrap_or_default();
                            let name = name.rsplit_once('.').map_or(name, |(stem, _)| stem);
                            lib.draft = Some((tab, format!("{}{name}", lib.folder)));
                        }
                        if current.is_some() {
                            save = ui
                                .add_enabled(!self.busy, Button::new("保存修改"))
                                .on_hover_text(
                                    "Ctrl+S · 先检查原件是否变化，请避免与其他窗口同时写入",
                                )
                                .clicked();
                        }
                    });
                    if let Some(remote) = current {
                        ui.add(
                            egui::Label::new(RichText::new(&remote.name).size(12.).color(BLUE))
                                .truncate(),
                        )
                        .on_hover_text(&remote.name);
                    } else {
                        ui.label(
                            RichText::new(if self.remote.is_some() {
                                "来源用户或后端不同，另存将新建副本。"
                            } else {
                                "新建后，Ctrl+S 将保存到该后端。"
                            })
                            .size(12.)
                            .weak(),
                        );
                    }
                }
            });
        let result = if hide {
            self.library.hide();
            Ok(())
        } else if let Some(action) = action {
            self.profile_action(action)
        } else if let Some(name) = clicked {
            self.library_open(name)
        } else if save || target.is_some() {
            self.library_save(target, false)
        } else {
            Ok(())
        };
        if let Err(e) = result {
            self.library_error(e);
        }
    }
}

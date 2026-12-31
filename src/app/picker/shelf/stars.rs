//! 节点收藏属于服务器和用户，不属于画布。后台请求只带设置路径，不发送工作流。
//! 文件夹采用原版 V2 的 “目录/” 及 “目录/节点类型” 形式，保留未知插件路径。
use super::*;
use library::{NodeStars, Profile};

type Paths = BTreeSet<String>;

#[derive(Default)]
pub(super) struct Stars {
    account: Option<(String, Profile)>,
    pub(super) pending: Option<Receiver<Result<NodeStars>>>,
    pub(super) snapshot: NodeStars,
    pub(super) edit: Option<folders::Editor>,
    writing: bool,
    pub(super) error: Option<String>,
    pub(super) folder: String,
    draft: Option<String>,
}

impl Stars {
    pub(super) fn request(&mut self, change: Option<NodeStars>) {
        let Some((base, user)) = self.account.clone() else {
            return;
        };
        self.edit = None;
        self.draft = None;
        let change = change.map(|next| (self.snapshot.clone(), next));
        let (tx, rx) = mpsc::channel();
        self.pending = Some(rx);
        self.writing = change.is_some();
        self.error = None;
        std::thread::spawn(move || {
            let _ = tx.send(library::node_stars(&base, &user, change));
        });
    }

    pub(super) fn enabled(&self) -> bool {
        self.pending.is_none() && self.error.is_none()
    }

    pub(super) fn hint(&self) -> &'static str {
        if self.account.is_some() {
            "星标会保存到当前后端用户的原版收藏"
        } else {
            "离线收藏仅当前窗口有效"
        }
    }

    pub(super) fn clear_editor(&mut self) {
        self.edit = None;
        self.draft = None;
    }

    pub(super) fn edit_folder(&mut self, path: &str, action: folders::Mode) {
        self.draft = None;
        self.edit = Some(folders::Editor::new(&self.snapshot, path, action));
    }

    fn status(&mut self, ui: &mut Ui) {
        let Some((_, user)) = &self.account else {
            return;
        };
        let label = if self.pending.is_some() {
            if self.writing {
                "正在保存收藏"
            } else {
                "正在读取收藏"
            }
            .to_owned()
        } else if user.id.is_empty() {
            "收藏保存到后端".into()
        } else {
            format!("收藏保存到 {}", user.name)
        };
        ui.horizontal(|ui| {
            if ui
                .add_enabled(self.pending.is_none(), Button::new("刷新收藏"))
                .clicked()
            {
                self.request(None);
            }
            ui.add(egui::Label::new(label).truncate());
        });
        if let Some(error) = &self.error {
            ui.colored_label(ui.visuals().warn_fg_color, error);
        }
    }
}

impl App {
    /// 和工作流库共用用户选择。未选用户的多用户服务由 /users 检查拦截。
    /// 关闭侧栏后仍接收写入回执，切换账号则丢弃原接收端，不显示前一用户的路径。
    pub(in crate::app) fn poll_node_stars(&mut self, ctx: &Context) {
        let shelf = &mut self.node_library;
        if shelf.stars.account.as_ref().is_some_and(|(base, user)| {
            base != &self.base || user.id != self.library.profile.id || self.reconnect.is_some()
        }) {
            shelf.stars = Stars::default();
            shelf.favorites.clear();
            shelf.refresh();
        }
        if shelf.open
            && shelf.stars.account.is_none()
            && self.reconnect.is_none()
            && self.catalog.is_object()
            && crate::valid_server(&self.base)
        {
            shelf.favorites.clear();
            shelf.stars = Stars {
                account: Some((self.base.clone(), self.library.profile.clone())),
                ..Default::default()
            };
            shelf.refresh();
            shelf.stars.request(None);
        }
        let Some(rx) = &shelf.stars.pending else {
            return;
        };
        let result = match rx.try_recv() {
            Ok(res) => res,
            Err(mpsc::TryRecvError::Empty) => {
                ctx.request_repaint_after(Duration::from_millis(35));
                return;
            }
            Err(_) => Err(anyhow::anyhow!("节点收藏线程已结束，请刷新")),
        };
        shelf.stars.pending = None;
        shelf.stars.writing = false;
        match result {
            Ok(paths) => shelf.install_stars(paths),
            Err(err) => {
                let msg = format!("节点收藏 · {err}。可按 W 检查用户选择。");
                self.status = msg.clone();
                shelf.stars.error = Some(msg);
            }
        }
        ctx.request_repaint();
    }
}

impl Shelf {
    pub(in crate::app) fn writing(&self) -> bool {
        self.stars.writing
    }

    fn install_stars(&mut self, snapshot: NodeStars) {
        self.favorites = snapshot.rows.iter().cloned().collect();
        self.stars.snapshot = snapshot;
        self.stars.clear_editor();
        if !self
            .favorites
            .iter()
            .any(|p| p.starts_with(&self.stars.folder))
        {
            self.stars.folder.clear();
        }
        // 普通列表的显示只依赖星标状态，异步返回时不要中断正在拖入的节点。
        if self.only_favorites {
            self.rebuild()
        }
    }

    pub(super) fn change_stars(&mut self, next: Paths) {
        if !self.stars.enabled() || next == self.favorites {
            return;
        }
        let mut snapshot = self.stars.snapshot.clone();
        snapshot.rows.retain(|path| next.contains(path));
        snapshot
            .rows
            .extend(next.difference(&self.favorites).cloned());
        self.save_stars(snapshot);
    }

    fn save_stars(&mut self, snapshot: NodeStars) {
        if !self.stars.enabled() || snapshot == self.stars.snapshot {
            return;
        }
        if self.stars.account.is_some() {
            self.stars.request(Some(snapshot));
        } else {
            self.install_stars(snapshot);
        }
    }

    pub(super) fn star_controls(&mut self, ui: &mut Ui) -> bool {
        self.stars.status(ui);
        if !self.only_favorites {
            return false;
        }
        let mut changed = false;
        let mut add = None;
        ui.horizontal(|ui| {
            if !self.stars.folder.is_empty() && ui.small_button("← 上级").clicked() {
                let path = self.stars.folder.trim_end_matches('/');
                self.stars.folder = path
                    .rsplit_once('/')
                    .map_or(String::new(), |(parent, _)| format!("{parent}/"));
                self.stars.clear_editor();
                changed = true;
            }
            if ui
                .add_enabled(self.stars.enabled(), Button::new("新建文件夹"))
                .clicked()
            {
                self.stars.edit = None;
                self.stars.draft = Some(String::new());
            }
            let path = &self.stars.folder;
            ui.add(egui::Label::new(if path.is_empty() { "根目录" } else { path }).truncate())
                .on_hover_text(path);
        });
        if let Some(mut editor) = self.stars.edit.take() {
            match editor.show(ui, &self.stars.snapshot) {
                folders::Reply::Apply(next) => self.save_stars(next),
                folders::Reply::Keep => self.stars.edit = Some(editor),
                folders::Reply::Cancel => {}
            }
        }
        let mut close = false;
        if let Some(name) = &mut self.stars.draft {
            ui.horizontal(|ui| {
                ui.add(
                    egui::TextEdit::singleline(name)
                        .desired_width((ui.available_width() - 120.).max(66.))
                        .hint_text("文件夹名"),
                );
                let leaf = name.trim();
                let path = format!("{}{leaf}/", self.stars.folder);
                let valid = self.stars.pending.is_none()
                    && self.stars.error.is_none()
                    && !leaf.is_empty()
                    && !leaf.contains('/')
                    && !leaf.chars().any(char::is_control)
                    && !self.favorites.iter().any(|p| p.starts_with(&path));
                if ui
                    .add_enabled(valid, Button::new("创建"))
                    .on_disabled_hover_text("名称不能为空、重复或包含 /")
                    .clicked()
                {
                    add = Some(path);
                    close = true;
                }
                close |= ui.button("取消").clicked();
            });
        }
        if close {
            self.stars.draft = None
        }
        if let Some(path) = add {
            let mut next = self.favorites.clone();
            next.insert(path);
            self.change_stars(next);
        }
        changed
    }

    /// 先按节点目录的查询顺序取得类型，再用收藏路径确定父目录。收藏目录与
    /// 插件分类是两棵独立的树，同一个类型在不同收藏目录中可以出现多次。
    pub(super) fn saved_rows(&mut self) {
        let p = &self.picker;
        let entries = p.entries.as_deref().unwrap_or_default();
        let ranks: BTreeMap<_, _> = p
            .matches
            .iter()
            .enumerate()
            .map(|(rank, &i)| (entries[i].class.as_str(), (rank, i)))
            .collect();
        let mut folders = BTreeMap::<String, usize>::new();
        let mut items = Vec::new();
        for path in &self.favorites {
            let Some(local) = path.strip_prefix(&self.stars.folder) else {
                continue;
            };
            let leaf = local.rsplit('/').next().unwrap_or_default();
            if p.query.trim().is_empty()
                && let Some((folder, _)) = local.split_once('/')
            {
                let count = folders
                    .entry(format!("{}{folder}/", self.stars.folder))
                    .or_default();
                *count += usize::from(ranks.contains_key(leaf));
            } else if let Some(&(rank, i)) = ranks.get(leaf) {
                items.push((rank, i, path.clone()));
            }
        }
        items.sort_unstable();
        self.rows
            .extend(folders.into_iter().map(|(path, n)| Row::Category(path, n)));
        self.rows
            .extend(items.into_iter().map(|(_, i, path)| Row::Saved(i, path)));
    }
}

/// 目录中的星标兼容原版的类名和完整分类路径。收藏视图只移除点中的那一项，
/// 防止移除子目录中的节点时同时取消另一个目录或根目录中的同名收藏。
pub(super) fn star(
    ui: &mut Ui,
    rect: Rect,
    entry: &Entry,
    saved: Option<&str>,
    paths: &Paths,
    enabled: bool,
) -> Option<Paths> {
    let class = entry.class.as_str();
    let qualified = format!("{}/{class}", entry.info.category);
    let selected = saved.is_some() || paths.contains(class) || paths.contains(&qualified);
    if !enabled {
        ui.painter().text(
            rect.center(),
            egui::Align2::CENTER_CENTER,
            if selected { "★" } else { "☆" },
            egui::FontId::proportional(14.),
            ui.visuals().weak_text_color(),
        );
        return None;
    }
    let button = Button::new(if selected { "★" } else { "☆" }).frame(false);
    let response = ui
        .put(rect, button)
        .on_hover_text("单击切换收藏 · 右键选择文件夹");

    if response.clicked() {
        let mut next = paths.clone();
        if let Some(path) = saved {
            next.remove(path);
        } else if selected {
            next.remove(class);
            next.remove(&qualified);
        } else {
            next.insert(class.to_owned());
        }
        return Some(next);
    }
    let mut action = None;
    response.context_menu(|ui| {
        ui.strong("添加到收藏");
        let mut folders = BTreeSet::from([""]);
        for path in paths {
            for (i, _) in path.match_indices('/') {
                folders.insert(&path[..=i]);
            }
        }
        ScrollArea::vertical().max_height(300.).show(ui, |ui| {
            for folder in folders {
                let path = format!("{folder}{class}");
                let name = if folder.is_empty() {
                    "根目录"
                } else {
                    folder
                };
                if ui
                    .add_enabled(!paths.contains(&path), Button::new(name))
                    .clicked()
                {
                    let mut next = paths.clone();
                    next.insert(path);
                    action = Some(next);
                    ui.close();
                }
            }
        });
    });
    action
}

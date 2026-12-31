//! 在工作流库内选择 ComfyUI 用户。只改变后端文件与收藏的归属，
//! 不把共享推理队列、标签或模型目录误当成用户专属资源。
use super::*;

pub(super) enum Action {
    Pick(Profile),
    Create(String),
    Star(String, bool),
}
impl Library {
    pub(super) fn install(&mut self, list: client::Listing) {
        // 刷新时原用户可能已被移除。即使列表为空也要立即丢弃旧的过滤条件和保存草稿。
        if self.profile.id != list.profile.id {
            self.query.clear();
            self.folder.clear();
            self.draft = None;
            self.only_stars = false;
        }
        self.users = list.users;
        self.profile = list.profile;
        self.ready = self.users.is_none() || !self.profile.id.is_empty();
        self.entries = list.entries;
        self.star_error = None;
        self.favorites = match list.stars {
            Ok(set) => set,
            Err(e) => {
                self.star_error = Some(format!("无法读取收藏 · {e}"));
                self.only_stars = false;
                HashSet::new()
            }
        };
        self.rebuild();
    }
    pub(super) fn select(&mut self, base: &str, profile: Profile) {
        // 新用户从干净的列表开始。丢弃旧接收端，避免慢请求覆盖另一用户的结果。
        let open = self.open;
        *self = Self {
            open,
            profile,
            ..Default::default()
        };
        if open {
            self.refresh(base);
        }
    }
    pub(super) fn profile_controls(&mut self, ui: &mut Ui, enabled: bool) -> Option<Action> {
        let mut action = None;
        if let Some(name) = &mut self.creating {
            ui.strong("新建后端用户");
            ui.weak("只创建后端资料和工作流目录，不提供密码保护。");
            ui.add(
                egui::TextEdit::singleline(name)
                    .hint_text("用户名")
                    .desired_width(f32::INFINITY),
            );
            let mut cancel = false;
            ui.horizontal(|ui| {
                if ui
                    .add_enabled(enabled && !name.trim().is_empty(), Button::new("确认创建"))
                    .clicked()
                {
                    action = Some(Action::Create(name.clone()));
                }
                cancel = ui.add_enabled(enabled, Button::new("取消")).clicked();
            });
            if cancel {
                self.creating = None;
                self.error.clear();
            }
            return action;
        }
        let Some(users) = &self.users else {
            // 切换模式或用户被删除后，允许放弃本次选择并重新读取当前服务的配置。
            if enabled
                && !self.profile.id.is_empty()
                && !self.ready
                && ui.button("重新选择用户").clicked()
            {
                return Some(Action::Pick(Profile::default()));
            }
            return None;
        };
        ui.horizontal(|ui| {
            if self.profile.id.is_empty() {
                ui.strong("选择工作流用户");
            } else {
                ui.add_enabled_ui(enabled, |ui| {
                    egui::ComboBox::from_id_salt("workflow-profile")
                        .width((ui.available_width() - 98.).max(90.))
                        .selected_text(&self.profile.name)
                        .truncate()
                        .show_ui(ui, |ui| {
                            for user in users {
                                if ui
                                    .selectable_label(self.profile.id == user.id, &user.name)
                                    .on_hover_text(&user.id)
                                    .clicked()
                                    && user.id != self.profile.id
                                {
                                    action = Some(Action::Pick(user.clone()));
                                }
                            }
                        });
                });
            }
            if ui.add_enabled(enabled, Button::new("新建用户")).clicked() {
                self.creating = Some(String::new());
                self.draft = None;
            }
        });
        if self.profile.id.is_empty() {
            ui.weak("请先选择用户，再打开对应的工作流和收藏。");
            egui::ScrollArea::vertical()
                .id_salt("workflow-profiles")
                .show(ui, |ui| {
                    for user in users {
                        let button = Button::new(&user.name)
                            .truncate()
                            .min_size(vec2(ui.available_width(), 32.));
                        if ui
                            .add_enabled(enabled, button)
                            .on_hover_text(&user.id)
                            .clicked()
                        {
                            action = Some(Action::Pick(user.clone()));
                        }
                    }
                });
        }
        action
    }
}

impl App {
    pub(super) fn profile_action(&mut self, action: Action) -> Result<()> {
        self.require_server()?;
        ensure!(
            !self.busy && self.library.pending.is_none(),
            "请先等待当前请求完成"
        );
        let lib = &mut self.library;
        lib.error.clear();
        // 收藏和创建用户均为显式写入，沿用工作流读写的互斥与回执检查。
        let tab = Some(self.tabs.id());
        match action {
            Action::Pick(profile) => {
                ensure!(
                    profile.id.is_empty()
                        || lib
                            .users
                            .as_ref()
                            .is_some_and(|list| list.contains(&profile)),
                    "用户列表已变化，请刷新"
                );
                lib.select(&self.base, profile);
            }
            Action::Create(name) => {
                ensure!(lib.users.is_some(), "当前服务不支持多用户");
                lib.pending = Some(request(&self.base, &lib.profile, tab, move |base, _| {
                    Ok(Reply::Created(client::create(base, &name)?))
                }));
                self.busy = true;
            }
            Action::Star(name, on) => {
                ensure!(
                    lib.ready
                        && lib.star_error.is_none()
                        && lib.entries.iter().any(|e| e.name == name),
                    "无法确认收藏对象，请刷新"
                );
                lib.pending = Some(request(&self.base, &lib.profile, tab, move |base, user| {
                    Ok(Reply::Stars(client::bookmark(base, user, &name, on)?))
                }));
                self.busy = true;
            }
        }
        Ok(())
    }
}

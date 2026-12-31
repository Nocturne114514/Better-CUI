//! 原版收藏的文件夹通过末尾的斜杠标识。按完整前缀维护路径，不能按显示名
//! 搜索替换，也不能用已安装的节点重新生成列表，否则会丢失未知插件和重复项。
use super::*;
use library::NodeStars;

const ICONS: [(&str, &str); 8] = [
    ("pi-bookmark-fill", "书签"),
    ("pi-folder", "文件夹"),
    ("pi-star", "星形"),
    ("pi-heart", "爱心"),
    ("pi-file", "文件"),
    ("pi-inbox", "收件箱"),
    ("pi-box", "方盒"),
    ("pi-briefcase", "公文包"),
];
const COLORS: [(&str, &str); 6] = [
    ("#a1a1aa", "默认"),
    ("#007bff", "蓝色"),
    ("#28a745", "绿色"),
    ("#dc3545", "红色"),
    ("#e83e8c", "粉色"),
    ("#ffc107", "黄色"),
];

#[derive(Clone, Copy, PartialEq)]
pub(super) enum Mode {
    Rename,
    Style,
    Delete,
}

pub(super) struct Editor {
    path: String,
    mode: Mode,
    name: String,
    icon: String,
    color: String,
    // 回放从实际布局取点，覆盖宽屏、换行及不同字体。前 8 个为图标，
    // 接下来 6 个为颜色，最后一个为保存按钮。
    pub(super) targets: [Option<Pos2>; 15],
}

pub(super) enum Reply {
    Keep,
    Cancel,
    Apply(NodeStars),
}

fn style<'a>(stars: &'a NodeStars, path: &str) -> (&'a str, &'a str) {
    let data = stars.styles.get(path).unwrap_or(&V::Null);
    (
        data["icon"].as_str().unwrap_or(ICONS[0].0),
        data["color"].as_str().unwrap_or(COLORS[0].0),
    )
}

impl Editor {
    pub(super) fn new(stars: &NodeStars, path: &str, mode: Mode) -> Self {
        let (icon, color) = style(stars, path);
        Self {
            path: path.to_owned(),
            mode,
            targets: [None; 15],
            name: path
                .trim_end_matches('/')
                .rsplit('/')
                .next()
                .unwrap_or_default()
                .to_owned(),
            icon: icon.into(),
            color: color.into(),
        }
    }

    fn target(&self, old: &NodeStars) -> Result<String> {
        let name = self.name.trim();
        ensure!(
            !name.is_empty() && !name.contains('/') && !name.chars().any(char::is_control),
            "请输入不含 / 的文件夹名称"
        );
        let parent = self
            .path
            .trim_end_matches('/')
            .rsplit_once('/')
            .map_or(String::new(), |(s, _)| format!("{s}/"));
        let target = format!("{parent}{name}/");
        ensure!(target != self.path, "请输入新名称");
        ensure!(
            !old.rows.iter().any(|p| p.starts_with(&target)) && !old.styles.contains_key(&target),
            "该名称已存在或已有样式"
        );
        Ok(target)
    }

    /// 将修改应用到副本。原版以被操作的完整目录路径为样式键，改名和删除
    /// 仅涉及这个键。其他独立样式（包括旧子路径）按原版保留。
    fn apply(&self, old: &NodeStars) -> Result<NodeStars> {
        let path = &self.path;
        ensure!(
            path.ends_with('/') && path != "/" && old.rows.iter().any(|p| p.starts_with(path)),
            "文件夹已变化"
        );
        let mut next = old.clone();
        match self.mode {
            Mode::Rename => {
                let target = self.target(old)?;
                for row in &mut next.rows {
                    if let Some(tail) = row.strip_prefix(path) {
                        *row = format!("{target}{tail}");
                    }
                }
                if let Some(data) = next.styles.remove(path) {
                    next.styles.insert(target, data);
                }
            }
            Mode::Delete => {
                next.rows.retain(|row| !row.starts_with(path));
                next.styles.remove(path);
            }
            Mode::Style => {
                let data = next.styles.entry(path.clone()).or_insert_with(|| json!({}));
                let obj = data
                    .as_object_mut()
                    .context("此样式由其他版本生成，不能编辑")?;
                for (key, value, default) in [
                    ("icon", &self.icon, ICONS[0].0),
                    ("color", &self.color, COLORS[0].0),
                ] {
                    if value == default {
                        obj.remove(key);
                    } else {
                        obj.insert(key.into(), V::String(value.clone()));
                    }
                }
                if obj.is_empty() {
                    next.styles.remove(path);
                }
            }
        }
        Ok(next)
    }

    pub(super) fn show(&mut self, ui: &mut Ui, old: &NodeStars) -> Reply {
        let mut reply = Reply::Keep;
        ui.group(|ui| {
            ui.set_max_width(ui.available_width());
            let title = match self.mode {
                Mode::Rename => "重命名",
                Mode::Delete => "删除文件夹",
                Mode::Style => "文件夹外观",
            };
            let heading = format!("{title}   ·   {}", self.path.trim_end_matches('/'));
            ui.add(egui::Label::new(RichText::new(heading).strong()).truncate())
                .on_hover_text(&self.path);
            let mut valid = true;
            let confirm = match self.mode {
                Mode::Rename => {
                    ui.add(
                        egui::TextEdit::singleline(&mut self.name)
                            .id_salt("bookmark-rename")
                            .desired_width(f32::INFINITY)
                            .hint_text("新名称"),
                    );
                    if let Err(e) = self.target(old) {
                        ui.weak(e.to_string());
                        valid = false;
                    }
                    "确认改名"
                }
                Mode::Style => {
                    // 缩窄侧栏时优先压缩控件间距，避免最后一项单独换行。
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = 3.;
                        let width = ((ui.available_width() - 21.) / 8.).floor().clamp(20., 32.);
                        for (i, (key, name)) in ICONS.into_iter().enumerate() {
                            let (r, res) = ui.allocate_exact_size(vec2(width, 30.), Sense::click());
                            self.targets[i] = Some(r.center());
                            if self.icon == key || res.hovered() {
                                ui.painter()
                                    .rect_filled(r, 4, ui.visuals().selection.bg_fill);
                            }
                            icon(ui.painter(), r.center(), key, &self.color);
                            if res.on_hover_text(name).clicked() {
                                self.icon = key.to_owned();
                            }
                        }
                    });
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = 3.;
                        let width = ((ui.available_width() - 15.) / 6.).floor().clamp(28., 44.);
                        for (i, (key, name)) in COLORS.into_iter().enumerate() {
                            let (r, choice) =
                                ui.allocate_exact_size(vec2(width, 38.), Sense::click());
                            self.targets[8 + i] = Some(r.center());
                            let selected = self.color == key;
                            let paint = ui.painter();
                            if selected || choice.hovered() {
                                paint.rect_filled(
                                    r,
                                    4,
                                    if selected {
                                        ui.visuals().selection.bg_fill
                                    } else {
                                        ui.visuals().widgets.hovered.bg_fill
                                    },
                                );
                            }
                            // 色带和文字分开，深色主题下也能辨认绿、蓝等较暗的色名。
                            let swatch =
                                Rect::from_min_size(r.min + vec2(4., 4.), vec2(r.width() - 8., 9.));
                            paint.rect_filled(swatch, 2, C::from_hex(key).unwrap());
                            paint.text(
                                r.center() + vec2(0., 6.),
                                egui::Align2::CENTER_CENTER,
                                name,
                                egui::FontId::proportional(12.),
                                ui.visuals().text_color(),
                            );
                            if choice.clicked() {
                                self.color = key.into();
                            }
                        }
                    });
                    if ui.small_button("恢复默认外观").clicked() {
                        self.icon = ICONS[0].0.into();
                        self.color = COLORS[0].0.into();
                    }
                    "保存外观"
                }
                Mode::Delete => {
                    let (mut nodes, mut folders) = (0, BTreeSet::new());
                    for tail in old
                        .rows
                        .iter()
                        .filter_map(|row| row.strip_prefix(&self.path))
                    {
                        for (end, _) in tail.match_indices('/') {
                            folders.insert(&tail[..=end]);
                        }
                        nodes += usize::from(!tail.is_empty() && !tail.ends_with('/'));
                    }
                    ui.colored_label(
                        ui.visuals().warn_fg_color,
                        format!("删除此目录、{} 个子目录和 {nodes} 条收藏？", folders.len()),
                    );
                    ui.weak("保留工作流和节点。此操作无法撤销。");
                    "确认删除"
                }
            };
            ui.horizontal(|ui| {
                let apply = ui.add_enabled(valid, Button::new(confirm));
                self.targets[14] = Some(apply.rect.center());
                if apply.clicked() {
                    match self.apply(old) {
                        Ok(next) => reply = Reply::Apply(next),
                        Err(e) => {
                            ui.colored_label(ui.visuals().warn_fg_color, e.to_string());
                        }
                    }
                }
                if ui.button("取消").clicked() || ui.input(|i| i.key_pressed(Key::Escape)) {
                    reply = Reply::Cancel;
                }
            });
        });
        reply
    }
}

/// 以 16 点网格生成线条，交由原有 CPU 光栅器绘制。图标形状不依赖系统字体、
/// 浏览器图标库或 GPU 纹理，未知标识只在显示时回退为书签。
fn icon(p: &egui::Painter, center: Pos2, key: &str, color: &str) {
    let c = C::from_hex(color).unwrap_or(C::from_rgb(161, 161, 170));
    let point = |(x, y): (i32, i32)| center + vec2((x - 8) as f32, (y - 8) as f32);
    let line = |pts: &[(i32, i32)]| {
        p.add(egui::Shape::line(
            pts.iter().copied().map(point).collect(),
            egui::Stroke::new(1.5, c),
        ));
    };
    match key {
        "pi-folder" => line(&[(1, 3), (6, 3), (8, 5), (15, 5), (15, 14), (1, 14), (1, 3)]),
        "pi-star" => line(&[
            (8, 1),
            (10, 6),
            (15, 6),
            (11, 9),
            (13, 15),
            (8, 12),
            (3, 15),
            (5, 9),
            (1, 6),
            (6, 6),
            (8, 1),
        ]),
        "pi-heart" => line(&[
            (8, 14),
            (2, 8),
            (1, 5),
            (3, 2),
            (6, 2),
            (8, 4),
            (10, 2),
            (13, 2),
            (15, 5),
            (14, 8),
            (8, 14),
        ]),
        "pi-file" => {
            line(&[(3, 1), (9, 1), (13, 5), (13, 15), (3, 15), (3, 1)]);
            line(&[(9, 1), (9, 5), (13, 5)]);
        }
        "pi-inbox" => {
            line(&[(1, 9), (4, 3), (12, 3), (15, 9), (15, 14), (1, 14), (1, 9)]);
            line(&[(1, 9), (5, 9), (6, 11), (10, 11), (11, 9), (15, 9)]);
        }
        "pi-box" => {
            line(&[(8, 1), (15, 5), (15, 11), (8, 15), (1, 11), (1, 5), (8, 1)]);
            line(&[(1, 5), (8, 9), (15, 5)]);
            line(&[(8, 9), (8, 15)]);
        }
        "pi-briefcase" => {
            line(&[(1, 5), (15, 5), (15, 14), (1, 14), (1, 5)]);
            line(&[(5, 5), (5, 2), (11, 2), (11, 5)]);
            line(&[(1, 8), (8, 10), (15, 8)]);
        }
        _ => {
            p.rect_filled(Rect::from_min_max(point((3, 1)), point((13, 11))), 1, c);
            for x in [3, 13] {
                p.add(egui::Shape::convex_polygon(
                    vec![point((x, 10)), point((8, 10)), point((x, 15))],
                    c,
                    egui::Stroke::NONE,
                ));
            }
        }
    }
}

pub(super) fn draw(p: &egui::Painter, at: Pos2, book: &NodeStars, path: &str) {
    let (id, color) = style(book, path);
    icon(p, at, id, color);
}

pub(super) fn menu(ui: &mut Ui, action: &mut Option<Mode>) {
    for (mode, label) in [
        (Mode::Rename, "重命名"),
        (Mode::Style, "自定义外观"),
        (Mode::Delete, "删除文件夹"),
    ] {
        if ui.button(label).clicked() {
            *action = Some(mode);
            ui.close();
        }
    }
}

impl Shelf {
    /// 仅显式开启的离线示例使用此夹具，绝不将诊断收藏发送到服务。
    pub(in crate::app) fn folder_demo(&mut self) {
        self.search_for("");
        self.only_favorites = true;
        let mut book = NodeStars::default();
        for (folder, kind, icon, color) in [
            ("分镜/", "EmptyImage", "pi-star", "#ffc107"),
            ("蒙版/", "SolidMask", "pi-folder", "#28a745"),
            ("预览/", "PreviewImage", "pi-heart", "#e83e8c"),
        ] {
            book.rows.extend([folder.into(), format!("{folder}{kind}")]);
            book.styles
                .insert(folder.into(), json!({"icon":icon,"color":color}));
        }
        self.favorites = book.rows.iter().cloned().collect();
        self.stars.snapshot = book;
        self.stars.edit_folder("分镜/", Mode::Style);
    }

    /// 每个控件在松开后下一帧核对，再向下一个控件注入按下。避免只对比最终值，
    /// 使中途漏掉图标或颜色切换也能被发现。
    pub(in crate::app) fn folder_step(
        &mut self,
        phase: usize,
        alternate: bool,
    ) -> Result<Option<Pos2>> {
        // 相邻轮次错开一次，轮流写入公文包与默认书签。重复保存同样的值会
        // 走无变化分支，测不到移除默认样式后的列表重建和整栏重绘。
        let target = |i: usize| match i {
            0..=7 if alternate => (i + 1) % 8,
            8..=13 if alternate => 8 + (i - 7) % 6,
            _ => i,
        };
        if phase == 30 {
            let (id, tint) = style(&self.stars.snapshot, "分镜/");
            ensure!(
                self.stars.edit.is_none()
                    && id == ICONS[target(7)].0
                    && tint == COLORS[target(13) - 8].0,
                "外观保存失败"
            );
            self.stars.edit_folder("分镜/", Mode::Style);
            return Ok(None);
        }
        if phase == 31 {
            return Ok(None);
        }
        let editor = self.stars.edit.as_ref().context("样式编辑器意外关闭")?;
        if phase > 0 && phase.is_multiple_of(2) {
            let prev = target(phase / 2 - 1);
            ensure!(
                if prev < 8 {
                    editor.icon == ICONS[prev].0
                } else {
                    editor.color == COLORS[prev - 8].0
                },
                "第 {prev} 个外观控件没有切换"
            );
        }
        Ok(Some(
            editor.targets[target(phase / 2)].context("未绘制文件夹外观控件")?,
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn shelf_folder_preserve_and_validate() -> Result<()> {
        let mut book = NodeStars {
            rows: [
                "分镜/",
                "分镜/未知",
                "分镜/未知",
                "分镜/子/分镜/X",
                "分镜2/未知",
                "已有/X",
            ]
            .map(String::from)
            .into(),
            ..Default::default()
        };
        book.styles.insert(
            "分镜/".into(),
            json!({"color":"#fdb623","icon":"extension","future":[3]}),
        );
        let mut rename = Editor::new(&book, "分镜/", Mode::Rename);
        for name in ["", " ", "分镜", "已有", "a/b", "x\ny"] {
            rename.name = name.to_owned();
            ensure!(rename.apply(&book).is_err(), "名称检查失效");
        }
        rename.name = "镜头".into();
        let moved = rename.apply(&book)?;
        ensure!(
            moved.rows
                == [
                    "镜头/",
                    "镜头/未知",
                    "镜头/未知",
                    "镜头/子/分镜/X",
                    "分镜2/未知",
                    "已有/X"
                ]
                && moved.styles["镜头/"] == book.styles["分镜/"],
            "改名破坏重复项或样式"
        );
        let mut style = Editor::new(&moved, "镜头/", Mode::Style);
        style.icon = ICONS[0].0.into();
        style.color = COLORS[0].0.into();
        ensure!(
            style.apply(&moved)?.styles["镜头/"] == json!({"future":[3]}),
            "默认样式应省略并保留扩展"
        );
        let after = Editor::new(&moved, "镜头/", Mode::Delete).apply(&moved)?;
        ensure!(
            after.styles.is_empty() && after.rows == ["分镜2/未知", "已有/X"],
            "删除路径越界"
        );
        Ok(())
    }
}

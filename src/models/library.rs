//! 模型侧栏。目录切换直接丢弃旧接收端，旧请求不能填入新目录。
//! 只解码可见行，失败的缩略图也缓存，避免缺图时每帧向后端重试。
use super::*;
use crate::canvas::BLUE;
use egui::{
    Align2, Color32 as C, Context as Ctx, FontId, Pos2, Rect, Sense, TextureHandle, Ui, vec2,
};
use std::{
    collections::VecDeque,
    sync::mpsc::{self, Receiver},
    thread,
};

enum Reply {
    Files(Result<Vec<Model>>),
    Thumb(usize, Option<egui::ColorImage>),
    Done,
}

#[derive(Default)]
pub struct Library {
    pub open: bool,
    pub refresh_catalog: bool,
    pub kind: usize,
    pub loader: usize,
    pub entries: Vec<Model>,
    base: String,
    initialized: bool,
    merged: bool,
    error: Option<String>,
    sort: usize,
    query: String,
    filtered: Vec<usize>,
    selected: Option<usize>,
    dragged: Option<usize>,
    pending: Option<Receiver<Reply>>,
    cache: VecDeque<(usize, Option<TextureHandle>)>,
    generation: u64,
    #[cfg(test)]
    pub cards: Vec<(usize, Rect)>,
}

impl Library {
    /// 跨工作流切换时不能把尚未松开的卡片应用到新文档。
    pub fn cancel_drag(&mut self) {
        self.dragged = None;
    }
    /// 无头截图需要在第一帧之前收到图片，不能先消耗字体贴图。交互窗口使用异步加载。
    pub fn preload(&mut self, ctx: &Ctx, base: &str) -> Result<()> {
        self.open = true;
        self.base = base.into();
        self.files(fetch(base, self.kind)?);
        let agent = backend::http();
        for i in self.filtered.iter().take(10).copied().collect::<Vec<_>>() {
            let image = thumbnail(&agent, base, self.kind, &self.entries[i]).ok();
            self.put(ctx, i, image);
        }
        Ok(())
    }
    /// 目录和图片共用一个通道。只断开图片批次，保留未完成的模型列表请求。
    pub fn clear_previews(&mut self) {
        self.cache.clear();
        if self.initialized {
            self.pending = None;
        }
    }
    pub fn preview_count(&self) -> usize {
        self.cache.iter().filter(|(_, t)| t.is_some()).count()
    }
    pub fn refresh(&mut self) {
        self.pending = None;
        self.entries.clear();
        self.filtered.clear();
        self.cache.clear();
        self.selected = None;
        self.dragged = None;
        self.error = None;
        self.initialized = false;
        self.merged = false;
        self.generation = self.generation.wrapping_add(1);
    }
    pub fn focus(&mut self, kind: usize, loader: usize) {
        self.open = true;
        if self.kind != kind {
            self.kind = kind;
            self.query.clear();
            self.refresh();
        }
        self.loader = loader;
    }
    fn files(&mut self, entries: Vec<Model>) {
        self.initialized = true;
        self.entries = entries;
        self.filter();
    }
    /// 部分插件维护独立的文件扩展名或目录，例如 GGUF。把后端 COMBO 里
    /// 存在但通用目录缺失的选项作为无缩略图条目，保持先前的卡片索引不变。
    fn merge_options(&mut self, catalog: &V) {
        if !self.initialized || self.merged || !catalog.is_object() {
            return;
        }
        self.merged = true;
        let mut seen: HashSet<_> = self
            .entries
            .iter()
            .map(|e| e.name.replace('\\', "/"))
            .collect();
        let mut extra = vec![];
        for &(class, field) in KINDS[self.kind].loaders {
            let spec = prompt::spec(&catalog[class], field);
            for name in prompt::options(spec).iter().filter_map(V::as_str) {
                if relative(name) && seen.insert(name.replace('\\', "/")) {
                    extra.push(V::String(name.into()));
                }
            }
        }
        if !extra.is_empty() {
            self.entries
                .extend(parse_entries(&V::Array(extra)).expect("已确定为数组"));
            mark_collisions(&mut self.entries);
            self.filter();
        }
    }
    fn filter(&mut self) {
        let query = self.query.to_lowercase().replace('\\', "/");
        self.filtered = (0..self.entries.len())
            .filter(|&i| {
                query
                    .split_whitespace()
                    .all(|k| self.entries[i].search.contains(k))
            })
            .collect();
        self.filtered.sort_by(|&a, &b| {
            let (a, b) = (&self.entries[a], &self.entries[b]);
            match self.sort {
                1 => b.modified.total_cmp(&a.modified),
                2 => b.size.cmp(&a.size),
                _ => a.search.cmp(&b.search),
            }
        });
        if self.selected.is_some_and(|i| !self.filtered.contains(&i)) {
            self.selected = None;
        }
        self.generation = self.generation.wrapping_add(1);
    }
    fn put(&mut self, ctx: &Ctx, i: usize, image: Option<egui::ColorImage>) {
        if self.cache.len() >= 64 {
            self.cache.pop_front();
        }
        self.cache.push_back((
            i,
            image.map(|img| {
                ctx.load_texture(format!("model-{i}"), img, egui::TextureOptions::LINEAR)
            }),
        ));
    }
    fn poll(&mut self, ctx: &Ctx, base: &str) {
        if self.base != base {
            self.refresh();
            self.base = base.into();
        }
        if !self.initialized && self.pending.is_none() {
            let (tx, rx) = mpsc::sync_channel(2);
            self.pending = Some(rx);
            let (base, kind, ctx) = (base.to_string(), self.kind, ctx.clone());
            thread::spawn(move || {
                let _ = tx.send(Reply::Files(fetch(&base, kind)));
                ctx.request_repaint();
            });
        }
        while let Some(rx) = &self.pending {
            match rx.try_recv() {
                Ok(Reply::Files(data)) => {
                    self.pending = None;
                    match data {
                        Ok(entries) => self.files(entries),
                        Err(e) => {
                            self.initialized = true;
                            self.error = Some(format!("目录读取失败 · {e}"));
                        }
                    }
                }
                Ok(Reply::Thumb(i, img)) => self.put(ctx, i, img),
                Ok(Reply::Done) => self.pending = None,
                Err(mpsc::TryRecvError::Empty) => break,
                Err(mpsc::TryRecvError::Disconnected) => {
                    self.pending = None;
                    self.initialized = true;
                    self.error = Some("模型库请求中断，请刷新".into());
                }
            }
        }
        if self.pending.is_some() {
            ctx.request_repaint_after(std::time::Duration::from_millis(100));
        }
    }
    fn request(&mut self, ctx: &Ctx, indices: &[usize]) {
        if self.pending.is_some() {
            return;
        }
        let jobs: Vec<_> = indices
            .iter()
            .filter(|&&i| {
                self.entries[i].preview.is_some() && !self.cache.iter().any(|(k, _)| *k == i)
            })
            .take(8)
            .map(|&i| (i, self.entries[i].clone()))
            .collect();
        if jobs.is_empty() {
            return;
        }
        let (tx, rx) = mpsc::sync_channel(2);
        self.pending = Some(rx);
        // winit 空闲时可能已经进入 Wait，必须在启动工作线程的这一帧登记唤醒。
        ctx.request_repaint_after(std::time::Duration::from_millis(60));
        let (base, kind, ctx) = (self.base.clone(), self.kind, ctx.clone());
        thread::spawn(move || {
            let agent = backend::http();
            for (i, m) in jobs {
                let img = thumbnail(&agent, &base, kind, &m).ok();
                if tx.send(Reply::Thumb(i, img)).is_err() {
                    return;
                }
                ctx.request_repaint();
            }
            let _ = tx.send(Reply::Done);
            ctx.request_repaint();
        });
    }

    /// 单击仅选卡，双击应用到兼容节点或新建。将“应用”和“新建”分开，避免在浏览时改动已连接的加载节点。
    pub fn show(
        &mut self,
        ui: &mut Ui,
        base: &str,
        node: Option<&V>,
        catalog: &V,
    ) -> Option<(usize, bool)> {
        let mut action = None;
        ui.add_space(6.);
        ui.horizontal(|ui| {
            ui.heading("模型库");
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if ui.small_button("关闭").clicked() {
                    self.open = false;
                    self.dragged = None;
                }
                if ui.small_button("刷新").clicked() {
                    self.refresh_catalog = true;
                    self.refresh();
                }
            });
        });
        let mut kind = self.kind;
        ui.horizontal(|ui| {
            egui::ComboBox::from_id_salt("folder")
                .selected_text(KINDS[kind].label)
                .show_ui(ui, |ui| {
                    for (i, k) in KINDS.iter().enumerate() {
                        ui.selectable_value(&mut kind, i, k.label);
                    }
                });
            let sorts = ["名称", "最近修改", "文件大小"];
            let prev = self.sort;
            egui::ComboBox::from_id_salt("sort")
                .selected_text(sorts[self.sort])
                .show_ui(ui, |ui| {
                    for (i, label) in sorts.iter().enumerate() {
                        ui.selectable_value(&mut self.sort, i, *label);
                    }
                });
            if prev != self.sort {
                self.filter();
            }
        });
        if kind != self.kind {
            self.focus(kind, 0);
        }
        self.poll(ui.ctx(), base);
        self.merge_options(catalog);
        if ui
            .add(
                egui::TextEdit::singleline(&mut self.query)
                    .desired_width(f32::INFINITY)
                    .hint_text("搜索文件夹或模型名称"),
            )
            .changed()
        {
            self.filter();
        }
        let k = &KINDS[self.kind];
        let active = node.and_then(|n| k.loaders.iter().position(|&(c, _)| n["type"] == c));
        let compatible = active.is_some();
        let mut field = active.unwrap_or(self.loader);
        if let Some(n) = node
            && n["type"] == k.loaders[self.loader].0
        {
            field = self.loader;
        }
        let caption = |i: usize| {
            let (class, field) = k.loaders[i];
            if k.loaders.iter().filter(|(c, _)| *c == class).count() > 1 {
                format!("{class} · {field}")
            } else {
                class.to_string()
            }
        };
        egui::ComboBox::from_id_salt("loader")
            .width(ui.available_width())
            .selected_text(caption(self.loader))
            .show_ui(ui, |ui| {
                for (i, (class, _)) in k.loaders.iter().enumerate() {
                    ui.add_enabled_ui(!catalog.is_object() || catalog[*class].is_object(), |ui| {
                        ui.selectable_value(&mut self.loader, i, caption(i));
                    });
                }
            });
        ui.horizontal(|ui| {
            ui.weak(format!(
                "{} / {} 项",
                self.filtered.len(),
                self.entries.len()
            ));
            if self.pending.is_some() {
                ui.spinner();
            }
            if let Some(n) = node
                && compatible
            {
                ui.colored_label(
                    BLUE,
                    format!("→ #{} · {}", key(&n["id"]), k.loaders[field].1),
                );
            }
        });
        let mut visible = vec![];
        #[cfg(test)]
        self.cards.clear();
        let height = (ui.available_height() - 112.).max(70.);
        if let Some(e) = &self.error {
            ui.colored_label(C::LIGHT_RED, e);
        } else if self.initialized && self.filtered.is_empty() {
            ui.weak(if self.entries.is_empty() {
                "这个分类没有模型"
            } else {
                "没有匹配的模型"
            });
        }
        egui::ScrollArea::vertical()
            .id_salt(("model-list", self.generation))
            .max_height(height)
            .auto_shrink([false, false])
            .show_rows(ui, 145., self.filtered.len().div_ceil(2), |ui, range| {
                let width = ((ui.available_width() - ui.spacing().item_spacing.x) / 2.).floor();
                for row in range {
                    ui.horizontal(|ui| {
                        for i in (row * 2)..(row * 2 + 2).min(self.filtered.len()) {
                            let idx = self.filtered[i];
                            visible.push(idx);
                            let m = &self.entries[idx];
                            let (rect, res) =
                                ui.allocate_exact_size(vec2(width, 145.), Sense::click_and_drag());
                            #[cfg(test)]
                            self.cards.push((idx, rect));
                            if res.clicked() {
                                self.selected = Some(idx);
                            }
                            if res.double_clicked() {
                                action = Some((idx, compatible));
                            }
                            if res.drag_started() {
                                self.dragged = Some(idx);
                            }
                            let bg = if res.hovered() {
                                C::from_rgb(55, 63, 78)
                            } else {
                                C::from_rgb(39, 43, 52)
                            };
                            let p = ui.painter_at(rect);
                            p.rect_filled(rect, 6, bg);
                            let bounds = Rect::from_min_size(
                                rect.min + vec2(4., 4.),
                                vec2(rect.width() - 8., 96.),
                            );
                            p.rect_filled(bounds, 4, C::from_gray(22));
                            if let Some(tex) = self
                                .cache
                                .iter()
                                .find(|(i, _)| *i == idx)
                                .and_then(|(_, t)| t.as_ref())
                            {
                                let size = tex.resolution_vec2();
                                let ratio = (bounds.width() / size.x).min(bounds.height() / size.y);
                                p.image(
                                    tex.id(),
                                    Rect::from_center_size(bounds.center(), size * ratio),
                                    Rect::from_min_max(Pos2::ZERO, egui::pos2(1., 1.)),
                                    C::WHITE,
                                );
                            } else {
                                p.text(
                                    bounds.center(),
                                    Align2::CENTER_CENTER,
                                    k.label,
                                    FontId::proportional(16.),
                                    C::from_gray(130),
                                );
                            }
                            if self.kind == 0 && m.ambiguous {
                                let badge =
                                    Rect::from_min_size(bounds.min + vec2(4., 4.), vec2(44., 21.));
                                p.rect_filled(badge, 4, C::from_rgb(100, 58, 16));
                                p.text(
                                    badge.center(),
                                    Align2::CENTER_CENTER,
                                    "重名",
                                    FontId::proportional(12.),
                                    C::from_rgb(255, 222, 163),
                                );
                            }
                            let path = stem(&m.name);
                            let (dir, title) = path.rsplit_once('/').unwrap_or(("", &path));
                            p.text(
                                rect.min + vec2(7., 103.),
                                Align2::LEFT_TOP,
                                title.chars().take(64).collect::<String>(),
                                FontId::proportional(13.),
                                C::WHITE,
                            );
                            let hint = if dir.is_empty() {
                                size(m.size)
                            } else {
                                dir.to_owned()
                            };
                            p.text(
                                rect.min + vec2(7., 123.),
                                Align2::LEFT_TOP,
                                hint,
                                FontId::proportional(11.),
                                C::from_gray(177),
                            );
                            if self.selected == Some(idx) {
                                p.rect_stroke(rect, 6, (1.8, BLUE), egui::StrokeKind::Inside);
                            }
                            res.on_hover_text(format!(
                                "{}\n{} · 拖到画布新建，双击应用或新建{}",
                                m.name,
                                size(m.size),
                                if self.kind == 0 && m.ambiguous {
                                    "\nLoRA Manager 无法区分短名，请用原生加载器核对完整路径"
                                } else {
                                    ""
                                }
                            ));
                        }
                    });
                }
            });
        self.request(ui.ctx(), &visible);
        ui.separator();
        let selected = self.selected.and_then(|i| self.entries.get(i));
        ui.add(
            egui::Label::new(selected.map_or("选择模型，或直接拖到画布", |m| &m.name)).truncate(),
        );
        ui.horizontal(|ui| {
            let label = if node.is_some_and(|n| extensions::lora_list(text(&n["type"])))
                && self.kind == 0
            {
                "追加 LoRA"
            } else {
                "应用到选中节点"
            };
            if ui
                .add_enabled(compatible && selected.is_some(), egui::Button::new(label))
                .clicked()
            {
                action = self.selected.map(|i| (i, true));
            }
            if ui
                .add_enabled(selected.is_some(), egui::Button::new("新建节点"))
                .clicked()
            {
                action = self.selected.map(|i| (i, false));
            }
        });
        if let Some(i) = self.dragged
            && let Some(pos) = ui.ctx().pointer_hover_pos()
        {
            ui.ctx().debug_painter().text(
                pos + vec2(12., 12.),
                Align2::LEFT_TOP,
                stem(&self.entries[i].name),
                FontId::proportional(14.),
                C::WHITE,
            );
        }
        action
    }

    /// 只有在本帧的画布区域松开才新建，拖回侧栏或 Esc 取消时不更改文档。
    pub fn released(&mut self, ctx: &Ctx, rect: Rect) -> Option<(usize, Pos2)> {
        let i = self.dragged?;
        if ctx.input(|s| s.key_pressed(egui::Key::Escape)) {
            self.dragged = None;
            return None;
        }
        if ctx.input(|s| s.pointer.primary_down()) {
            return None;
        }
        self.dragged = None;
        let pos = ctx.pointer_interact_pos()?;
        (ctx.input(|s| s.pointer.primary_released()) && rect.contains(pos)).then_some((i, pos))
    }
}
fn size(bytes: Option<u64>) -> String {
    match bytes {
        Some(n) if n >= 1 << 30 => format!("{:.2} GiB", n as f64 / 1073741824.),
        Some(n) if n >= 1 << 20 => format!("{:.1} MiB", n as f64 / 1048576.),
        Some(n) => format!("{n} B"),
        None => "文件".to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn model_library_search_and_cache_bound() {
        let mut ui = Library::default();
        let entries=(0..10000).map(|i|json!({"name":format!("Summer/天空 {i:05}.safetensors"),"size":i,"modified":i,"pathIndex":2})).collect();
        ui.files(parse_entries(&V::Array(entries)).unwrap());
        ui.query = "SUMMER 天空 0999".into();
        ui.sort = 2;
        ui.filter();
        // 子串 0999 同时命中 09990..09999 和 00999，不是仅限数字前缀。
        let expected: Vec<usize> = (9990..10000).rev().chain([999]).collect();
        assert_eq!(ui.filtered, expected);
        let ctx = Ctx::default();
        for i in 0..85 {
            ui.put(&ctx, i, None);
        }
        assert_eq!(ui.cache.len(), 64);
        assert_eq!(ui.cache.front().unwrap().0, 21);
        let (tx, rx) = mpsc::sync_channel(2);
        ui.pending = Some(rx);
        ui.focus(3, 0);
        assert!(tx.send(Reply::Done).is_err());
        assert!(ui.entries.is_empty() && ui.cache.is_empty());
    }

    #[test]
    fn lora_stack_library_append_and_collision() -> Result<()> {
        let mut catalog = json!({});
        catalog[extensions::STACKER] = json!({"input":{"required":{"text":["AUTOCOMPLETE_TEXT_LORAS",{}],"loras":["LORAS",{}]}}});
        let mut panel = Library::default();
        panel.files(parse_entries(&json!([
            "a/model.safetensors",
            "b/model.pt",
            "Studio/蓝色 #2.safetensors",
            "Studio/Amber.pt"
        ]))?);
        assert!(assign(None, &catalog, 0, 3, &panel.entries[0], [0., 0.]).is_err());
        let mut n = assign(None, &catalog, 0, 3, &panel.entries[2], [0., 0.])?;
        assert_eq!(n["type"], extensions::STACKER);
        n["widgets_values"][2][0]["strength"] = json!(0.7);
        n["inputs"][2]["link"] = json!(14);
        let mut next = assign(Some(&n), &catalog, 0, 3, &panel.entries[3], [0., 0.])?;
        assert_eq!(next["inputs"], n["inputs"]);
        assert_eq!(next["widgets_values"][2][0]["strength"], 0.7);
        assert_eq!(next["widgets_values"][2][1]["name"], "Studio/Amber");
        next["inputs"][1]["link"] = json!(15);
        assert!(assign(Some(&next), &catalog, 0, 3, &panel.entries[3], [0., 0.]).is_err());
        Ok(())
    }

    #[test]
    fn model_library_dual_clip_and_gguf_select_exact_field() {
        let mut panel = Library::default();
        panel.focus(3, 2);
        panel.files(vec![]);
        let catalog = json!({
            "DualCLIPLoader":{"input":{"required":{"clip_name1":[["first","second"]],"clip_name2":[["first","second"]],"type":[["sdxl"]]}}},
            "CLIPLoaderGGUF":{"input":{"required":{"clip_name":[["extra.gguf"]]}}}
        });
        panel.merge_options(&catalog);
        assert_eq!(panel.entries.len(), 3);
        let n = assign(None, &catalog, 3, 2, &panel.entries[1], [1., 2.]).unwrap();
        assert_eq!(n["widgets_values"], json!(["first", "second", "sdxl"]));
        let mut linked = n.clone();
        linked["inputs"][1]["link"] = json!(5);
        assert!(assign(Some(&linked), &catalog, 3, 2, &panel.entries[0], [0., 0.]).is_err());
        assert!(assign(Some(&n), &catalog, 3, 2, &panel.entries[2], [0., 0.]).is_err());
    }

    /// 通用目录与加载器下拉项来自不同接口。合并时既要跨接口识别重名，
    /// 也要忽略仅斜杠方向不同的同一路径，保持已有卡片缩略图的下标。
    #[test]
    fn model_library_merged_collision() -> Result<()> {
        let mut ui = Library::default();
        ui.files(parse_entries(
            &json!([{"name":"A/蓝色.safetensors","pathIndex":1},
            "x/sky.pt","z/day.pt","z/day.pt"]),
        )?);
        let mut catalog = json!({"LoraLoader":{"input":{"required":{"lora_name":[["A/蓝色.safetensors","B/蓝色.pt","x\\sky.pt","C/DAY.safetensors"]]}}}});
        catalog[extensions::LOADER] = json!({"input":{}});
        ui.selected = Some(0);
        ui.merge_options(&catalog);
        assert_eq!(ui.entries.len(), 5);
        assert_eq!(ui.selected, Some(0));
        assert_eq!(ui.entries[0].preview, Some(1));
        assert!(!ui.entries[1].ambiguous);
        for i in [0, 2, 3, 4] {
            assert!(ui.entries[i].ambiguous);
            assert!(assign(None, &catalog, 0, 2, &ui.entries[i], [0., 0.]).is_err());
        }
        for i in [0, 3, 4] {
            let n = assign(None, &catalog, 0, 0, &ui.entries[i], [0., 0.])?;
            assert_eq!(text(&n["widgets_values"][0]), ui.entries[i].name);
        }
        Ok(())
    }

    /// 仅当测试显式给出路径时枚举本地权重文件名，不读取内容、不打开预览、不发送文件名。
    #[test]
    fn model_library_local_names() -> Result<()> {
        let Some(path) = std::env::var_os("BETTER_CUI_TEST_LORA_NAMES") else {
            return Ok(());
        };
        let root = std::path::PathBuf::from(path);
        let mut stack = vec![root.clone()];
        let mut names = vec![];
        while let Some(dir) = stack.pop() {
            for item in std::fs::read_dir(dir)? {
                let item = item?;
                let kind = item.file_type()?;
                let path = item.path();
                #[cfg(windows)]
                {
                    use std::os::windows::fs::MetadataExt;
                    if item.metadata()?.file_attributes() & 0x400 != 0 {
                        continue;
                    }
                }
                if kind.is_dir() {
                    stack.push(path);
                } else if kind.is_file()
                    && path
                        .extension()
                        .is_some_and(|s| s.eq_ignore_ascii_case("safetensors"))
                {
                    names.push(json!(
                        path.strip_prefix(&root)?.to_str().context("路径编码无效")?
                    ));
                }
            }
        }
        ensure!(!names.is_empty(), "没有可复核的 LoRA");
        // 同一份只读文件名列表可以验证真实工作流里的路径差异，不向后端上传。
        if let Some(folder) = std::env::var_os("BETTER_CUI_TEXT_WORKFLOWS") {
            let mut cat = json!({});
            for c in ["LoraLoader", "LoraLoaderModelOnly"] {
                cat[c] = json!({"input":{"required":{"lora_name":[names],"strength_model":["FLOAT"],"strength_clip":["FLOAT"]}}});
            }
            let (mut files, mut total, mut fixed, mut bypass) = (0, 0, 0, 0);
            for f in std::fs::read_dir(folder)? {
                let path = f?.path();
                if !path
                    .extension()
                    .is_some_and(|s| s.eq_ignore_ascii_case("json"))
                {
                    continue;
                }
                files += 1;
                let doc = load(&path)?;
                let report = crate::models::paths::Report::scan(&doc, &cat);
                let mut changes = vec![];
                for (i, row) in report.rows.iter().enumerate() {
                    if !matches!(row.class.as_str(), "LoraLoader" | "LoraLoaderModelOnly") {
                        continue;
                    }
                    total += 1;
                    if let Some(new) = &row.suggested {
                        changes.push((i, new.clone()));
                        bypass += usize::from(row.mode == 4);
                    }
                }
                if !changes.is_empty() {
                    let updated = report.changed(&doc, &cat, &changes)?;
                    assert!(
                        updated["links"] == doc["links"] && updated != doc && load(&path)? == doc
                    );
                    fixed += changes.len();
                }
            }
            println!(
                "model_paths_local files={files} review_native_lora={total} candidates={fixed} bypass={bypass} saved=0 submitted=0"
            );
        }
        let mut ui = Library::default();
        ui.files(parse_entries(&V::Array(names.clone()))?);
        ensure!(ui.entries.len() == names.len(), "模型路径解析异常");
        let catalog = json!({"LoraLoader":{"input":{"required":{"lora_name":[names]}}}});
        for entry in &ui.entries {
            let n = assign(None, &catalog, 0, 0, entry, [0., 0.])?;
            ensure!(n["widgets_values"][0] == entry.name, "原生路径写回异常");
        }
        let before = ui.entries.iter().filter(|e| e.ambiguous).count();
        let extra = format!("duplicate/{}", ui.entries[0].name);
        ui.merge_options(&json!({"LoraLoader":{"input":{"required":{"lora_name":[[extra]]}}}}));
        assert!(ui.entries[0].ambiguous && ui.entries.last().unwrap().ambiguous);
        println!(
            "real_lora_names={} original_ambiguous={before} native_paths=match injected_collision=detected weights_read=0",
            names.len()
        );
        Ok(())
    }

    #[test]
    fn model_library_paths_and_duplicate_titles() {
        let data = json!([{"name":"目录/Day #1%.safetensors","pathIndex":2},"other/Day #1%.pt",
            "/absolute","D:/not-relative","folder/../bad","name\\sub/file.safetensors"]);
        let entries = parse_entries(&data).unwrap();
        assert_eq!(entries.len(), 3);
        assert!(entries[0].ambiguous && entries[1].ambiguous);
        let url = preview_url("http://127.0.0.1:8188/prefix", 0, &entries[0]).unwrap();
        assert!(url.path().ends_with("/Day%20%231%25.safetensors"));
        assert!(url.fragment().is_none() && url.path().starts_with("/prefix/experiment/"));
        let mut catalog = json!({});
        catalog[extensions::LOADER] = json!({"input":{}});
        assert!(assign(None, &catalog, 0, 2, &entries[0], [0., 0.]).is_err());
        let n = assign(None, &catalog, 0, 2, &entries[2], [0., 0.]).unwrap();
        assert_eq!(n["widgets_values"][2][0]["name"], "name/sub/file");
    }
}

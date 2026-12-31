//! LoRA Manager 标签补全。默认只读节点声明，插件搜索由用户显式启用。
//! 本地索引和异步响应共用同一套草稿、键盘导航、候选绘制和应用流程。
mod remote;
use super::{relative, short};
use crate::{
    extensions,
    graph::{list, text},
    prompt,
};
use egui::{
    Context, Id, Key, TextEdit, Ui,
    text::{CCursor, CCursorRange},
};
use remote::{Remote, Reply};
use serde_json::Value as V;
use std::{
    collections::{HashMap, HashSet},
    ops::Range,
};

struct Item {
    path: String,
    name: String,
    lower: String,
    compact: String,
    short: String,
    ambiguous: bool,
}

fn normalize(s: &str) -> String {
    s.chars()
        .filter(|c| !c.is_whitespace() && !matches!(c, '-' | '_' | '\''))
        .collect()
}

impl Item {
    /// 与插件 full_path 格式一致。名称中的点可以是版本号，不能裁掉任意后缀。
    fn new(path: &str) -> Option<Self> {
        if !relative(path) || path.contains(['<', '>', '\r', '\n']) {
            return None;
        }
        let path = path.replace('\\', "/");
        let name = match path.rsplit_once('.') {
            Some((base, ext))
                if matches!(
                    ext.to_ascii_lowercase().as_str(),
                    "safetensors" | "ckpt" | "pt" | "bin"
                ) =>
            {
                base.to_owned()
            }
            _ => path.clone(),
        };
        if name.rsplit('/').next()?.trim().is_empty() {
            return None;
        }
        let lower = name.to_lowercase();
        Some(Self {
            name,
            compact: normalize(&lower),
            lower,
            short: short(&path),
            path,
            ambiguous: false,
        })
    }

    fn rank(&self, q: &str, compact: &str) -> Option<usize> {
        if self.lower == q {
            Some(0)
        } else if self.short.starts_with(q) {
            Some(1)
        } else if self.lower.contains(q) {
            Some(2)
        } else if !compact.is_empty() && self.compact.contains(compact) {
            Some(3)
        } else {
            None
        }
    }
}

/// 两个原生加载器一般返回同一批文件。跨加载器重复上报只计一次，
/// 不同目录下短名相同则拒绝代选，避免旧版仅按短名加载错误的权重。
fn build(catalog: &V) -> Vec<Item> {
    let mut items: Vec<Item> = Vec::new();
    let mut seen = HashSet::new();
    let mut stems = HashMap::<String, usize>::new();
    for class in ["LoraLoader", "LoraLoaderModelOnly"] {
        for file in prompt::options(prompt::spec(&catalog[class], "lora_name")) {
            let Some(path) = file.as_str() else { continue };
            if !seen.insert(path.replace('\\', "/")) {
                continue;
            }
            let Some(mut item) = Item::new(path) else {
                continue;
            };
            if let Some(first) = stems.insert(item.short.clone(), items.len()) {
                items[first].ambiguous = true;
                item.ambiguous = true;
            }
            items.push(item);
        }
    }
    items
}

/// egui 的光标按 Unicode 标量计数。仅在切片前换算为 UTF-8 下标，
/// 绝不以浏览器的 UTF-16 长度截断中文、补充平面字符或表情。
fn token(s: &str, caret: usize) -> Option<(Range<usize>, &str)> {
    let end = s
        .char_indices()
        .map(|(i, _)| i)
        .chain(std::iter::once(s.len()))
        .nth(caret)?;
    let prefix = &s[..end];
    let raw = prefix.rsplit([',', '>', '\r', '\n']).next()?.trim_start();
    let start = end - raw.len();
    let q = raw.trim_end();
    // 已进入权重部分时不能抢占方向键。显式键入标签前缀也可补全模型名。
    let q = q.strip_prefix("<lora:").unwrap_or(q);
    if q.is_empty() || q.starts_with('/') || q.contains(['<', ':']) || q.len() > 512 {
        return None;
    }
    Some((start..end, q))
}

fn insert(draft: &mut String, span: Range<usize>, name: &str, weight: &str) -> usize {
    let tag = format!("<lora:{name}:{weight}>,");
    let caret = draft[..span.start].chars().count() + tag.chars().count();
    draft.replace_range(span, &tag);
    caret
}

pub(crate) fn linked(node: &V) -> bool {
    list(&node["inputs"]).iter().any(|p| {
        !p["link"].is_null()
            && [text(&p["name"]), text(&p["widget"]["name"])]
                .iter()
                .any(|k| matches!(*k, "text" | "loras"))
    })
}

struct Menu {
    id: Id,
    frame: u64,
    draft: Id,
    span: Range<usize>,
    hits: Vec<usize>,
    plugin: Option<Vec<Item>>,
    cursor: usize,
    accept: bool,
    moved: bool,
    paints: usize,
}

#[derive(Default)]
pub(crate) struct Completion {
    remote: Remote,
    items: Option<Vec<Item>>,
    menu: Option<Menu>,
    // 命令行预览同样经过真实的草稿和匹配逻辑，不改动文档。
    preview: Option<String>,
    pub(crate) previewed: Option<usize>,
}

impl Completion {
    pub(crate) fn online(base: &str, catalog: &V) -> Self {
        let mut c = Self::default();
        if crate::valid_server(base)
            && [extensions::LOADER, extensions::STACKER]
                .iter()
                .any(|k| catalog[*k].is_object())
        {
            c.remote = Remote::online(base);
        }
        c
    }

    pub(crate) fn cancel(&mut self, id: Id) {
        self.remote.cancel(id);
        if self.menu.as_ref().is_some_and(|m| m.id == id) {
            self.menu = None;
        }
    }
    pub(crate) fn waiting(&self, id: Id) -> bool {
        self.remote.waiting(id)
    }

    #[cfg(test)]
    pub(crate) fn pending(&self, ctx: &Context) -> bool {
        self.remote.owner(ctx.cumulative_frame_nr()).is_some()
    }

    #[cfg(all(test, windows, feature = "metrics"))]
    pub(crate) fn enable_plugin_for_test(&mut self) {
        self.remote.enabled = true;
    }

    pub(crate) fn paints(&self) -> usize {
        self.menu.as_ref().map_or(0, |m| m.paints)
    }
    pub(crate) fn visible(&self) -> bool {
        self.menu.is_some()
    }
    pub(crate) fn preview(&mut self, q: String) {
        self.preview = Some(q);
        self.previewed = Some(0);
    }

    /// 在全局快捷键和多行编辑器之前取走候选按键。Esc 可能已由 egui
    /// 释放焦点，需依照前一帧记录处理。输入法上屏及其他组合键保留给编辑器。
    pub(crate) fn intercept(&mut self, ctx: &Context) -> bool {
        let frame = ctx.cumulative_frame_nr();
        if self.menu.as_ref().is_some_and(|m| frame > m.frame + 1) {
            self.menu = None;
        }
        let Some(id) = self
            .menu
            .as_ref()
            .map(|m| m.id)
            .or_else(|| self.remote.owner(frame))
        else {
            return false;
        };
        let key = ctx.input(|i| {
            if i.events.iter().any(|e| matches!(e, egui::Event::Ime(_))) {
                return None;
            }
            i.events.iter().find_map(|e| match e {
                egui::Event::Key {
                    key,
                    pressed: true,
                    modifiers,
                    ..
                } if (modifiers.is_none()
                    && matches!(
                        key,
                        Key::ArrowUp | Key::ArrowDown | Key::Tab | Key::Escape | Key::Enter
                    ))
                    || (*key == Key::Enter && modifiers.command) =>
                {
                    Some((*key, modifiers.command))
                }
                _ => None,
            })
        });
        let Some((key, command)) = key else {
            return false;
        };
        if !ctx.memory(|m| m.has_focus(id)) && !matches!(key, Key::Escape | Key::Tab) {
            self.cancel(id);
            return false;
        }
        // 请求尚未返回时方向键仍用于编辑，Tab 和回车不能误提交工作流。
        if self.menu.is_none() && matches!(key, Key::ArrowUp | Key::ArrowDown) {
            return false;
        }
        ctx.input_mut(|i| {
            i.events
                .retain(|e| !matches!(e,egui::Event::Key{key:k,pressed:true,..} if *k==key))
        });
        if command {
            return true;
        }
        ctx.memory_mut(|m| m.request_focus(id));
        if key == Key::Escape {
            self.cancel(id);
            return true;
        }
        let Some(menu) = self.menu.as_mut() else {
            return true;
        };
        match key {
            Key::ArrowDown => menu.cursor = (menu.cursor + 1).min(menu.hits.len() - 1),
            Key::ArrowUp => menu.cursor = menu.cursor.saturating_sub(1),
            _ => menu.accept = true,
        }
        menu.moved = true;
        true
    }

    /// 同一时刻只有获得焦点的文本框可以接管键盘。候选按匹配程度稳定排序，
    /// 只在键入或移动光标时查询，静止帧不扫描大目录。
    fn search(
        &mut self,
        catalog: &V,
        id: Id,
        draft: &str,
        caret: usize,
        frame: u64,
    ) -> Option<Menu> {
        let (span, term) = token(draft, caret)?;
        let names = Self::excluded(draft, &span)?;
        let q = term.replace('\\', "/").to_lowercase();
        let compact = normalize(&q);
        let items = self.items.get_or_insert_with(|| build(catalog));
        let mut groups: [Vec<usize>; 4] = Default::default();
        for (idx, item) in items.iter().enumerate() {
            if !item.ambiguous
                && !names.contains(&item.short)
                && let Some(rank) = item.rank(&q, &compact)
                && groups[rank].len() < 100
            {
                groups[rank].push(idx);
            }
        }
        let hits: Vec<_> = groups.into_iter().flatten().take(100).collect();
        Self::menu(id, draft, frame, span, hits, None)
    }

    fn excluded(draft: &str, span: &Range<usize>) -> Option<HashSet<String>> {
        let mut names = HashSet::new();
        for (range, row) in extensions::tags(draft) {
            // 光标可能从一个完整标签的尾部移回模型名中间。此时
            // 接受候选会留下半个权重后缀，保留普通文本编辑行为。
            if range.end > span.start && range.start < span.end {
                return None;
            }
            names.insert(
                text(&row["name"])
                    .rsplit(['/', '\\'])
                    .next()?
                    .to_lowercase(),
            );
        }
        Some(names)
    }

    /// 服务器负责搜索和排序。对照本地目录及同批返回结果检查短名歧义，
    /// 即使筛选只返回同名文件中的一个，也不能覆盖本地已知的冲突。
    fn plugin_hits(
        &mut self,
        catalog: &V,
        draft: &str,
        span: &Range<usize>,
        mut rows: Vec<Item>,
    ) -> Vec<Item> {
        let Some(mut skip) = Self::excluded(draft, span) else {
            return vec![];
        };
        let mut found = HashMap::new();
        for item in &rows {
            if let Some(previous) = found.insert(&item.short, &item.path)
                && previous != &item.path
            {
                skip.insert(item.short.clone());
            }
        }
        for item in self.items.get_or_insert_with(|| build(catalog)) {
            if let Some(path) = found.get(&item.short)
                && (item.ambiguous || **path != item.path)
            {
                skip.insert(item.short.clone());
            }
        }
        rows.retain(|item| skip.insert(item.short.clone()));
        rows
    }

    fn menu(
        id: Id,
        draft: &str,
        frame: u64,
        span: Range<usize>,
        hits: Vec<usize>,
        plugin: Option<Vec<Item>>,
    ) -> Option<Menu> {
        (!hits.is_empty()).then(|| Menu {
            id,
            frame,
            draft: Id::unique(draft),
            span,
            hits,
            plugin,
            cursor: 0,
            accept: false,
            moved: false,
            paints: 0,
        })
    }

    pub(crate) fn edit(
        &mut self,
        ui: &mut Ui,
        draft: &mut String,
        catalog: &V,
        connected: bool,
        id: Id,
    ) -> bool {
        if !connected && self.remote.controls(ui) {
            self.menu = None;
        }
        let preview = self.preview.take();
        if let Some(q) = &preview {
            if !draft.is_empty() {
                draft.push_str(", ");
            }
            draft.push_str(q);
        }
        let mut out = TextEdit::multiline(draft)
            .id(id)
            .desired_width(f32::INFINITY)
            .desired_rows(3)
            .hint_text("输入模型名或 <lora:名称:1.0>")
            .show(ui);
        let changed = out.response.changed() || preview.is_some();
        let frame = ui.ctx().cumulative_frame_nr();
        let mut cursor = out.cursor_range;
        if preview.is_some() {
            out.response.request_focus();
            cursor = Some(CCursorRange::one(CCursor::new(draft.chars().count())));
            out.state.cursor.set_char_range(cursor);
        }
        if connected {
            self.cancel(id);
            return changed;
        }
        let active =
            self.menu.as_ref().is_some_and(|m| m.id == id) || self.remote.owner(frame) == Some(id);
        let over_editor = out.response.contains_pointer();
        let moved = active
            && out.response.has_focus()
            && ui.input(|i| {
                i.key_pressed(Key::ArrowLeft)
                    || i.key_pressed(Key::ArrowRight)
                    || i.key_pressed(Key::Home)
                    || i.key_pressed(Key::End)
                    || i.pointer.any_pressed() && over_editor
                    || (self.menu.is_none()
                        && (i.key_pressed(Key::ArrowUp) || i.key_pressed(Key::ArrowDown)))
            });
        if changed || moved {
            self.menu = None;
            self.remote.clear();
            if let Some(c) = cursor.filter(|c| c.is_empty()) {
                let caret = c.primary.index.into();
                if !self.remote.enabled {
                    self.menu = self.search(catalog, id, draft, caret, frame);
                } else if changed
                    && preview.is_none()
                    && let Some((span, term)) = token(draft, caret)
                    && Self::excluded(draft, &span).is_some()
                {
                    self.remote.schedule(ui.ctx(), id, draft, span, None, term);
                }
            }
        }
        if let Some(reply) = self.remote.poll(ui, id, draft) {
            match reply {
                Reply::Candidates(rows, span) => {
                    let rows = self.plugin_hits(catalog, draft, &span, rows);
                    let hits = (0..rows.len()).collect();
                    self.menu = Self::menu(id, draft, frame, span, hits, Some(rows));
                    if self.menu.is_none() {
                        self.remote.empty(id);
                    }
                }
                Reply::Insert(name, weight, span) => {
                    let caret = insert(draft, span, &name, &weight);
                    out.state
                        .cursor
                        .set_char_range(Some(CCursorRange::one(CCursor::new(caret))));
                    out.state.store(ui.ctx(), id);
                    return true;
                }
            }
        }
        if preview.is_some() {
            self.previewed = Some(self.menu.as_ref().map_or(0, |m| m.hits.len()));
        }
        let Some(menu) = self.menu.as_mut().filter(|m| m.id == id) else {
            return changed;
        };
        if menu.draft != Id::unique(draft.as_str()) || frame > menu.frame + 1 {
            self.menu = None;
            return changed;
        }
        menu.frame = frame;
        let items = menu
            .plugin
            .as_deref()
            .or(self.items.as_deref())
            .unwrap_or_default();
        let mut pick = menu.accept.then_some(menu.cursor);
        // 正式窗口使用更高的按钮内边距。虚拟滚动的行高必须覆盖实际按钮，
        // 否则用方向键选到末尾时，最后几项可能仍在裁剪区外。
        let height = ui.spacing().interact_size.y.max(
            ui.text_style_height(&egui::TextStyle::Button) + 2. * ui.spacing().button_padding.y,
        );
        let mut scroll = egui::ScrollArea::vertical()
            .id_salt(id.with("matches"))
            .max_height((height + ui.spacing().item_spacing.y) * 5.);
        if menu.moved || changed {
            scroll = scroll.vertical_scroll_offset(
                menu.cursor.saturating_sub(3) as f32 * (height + ui.spacing().item_spacing.y),
            );
            menu.moved = false;
        }
        // 显式使用整行控件，长文件名只在悬停时展示完整路径。
        let mut painted = false;
        let results = scroll.show_rows(ui, height, menu.hits.len(), |ui, rows| {
            for row in rows {
                let name = &items[menu.hits[row]].name;
                let r = ui.add_sized(
                    [ui.available_width(), height],
                    egui::Button::selectable(menu.cursor == row, name).truncate(),
                );
                painted |= ui.is_rect_visible(r.rect);
                if r.on_hover_text(name).clicked() {
                    pick = Some(row);
                }
            }
        });
        // 诊断只计入可见区域内实际绘制过候选按钮的帧，不能只检查命中数量。
        menu.paints += usize::from(painted);
        if let Some(row) = pick {
            let item = &items[menu.hits[row]];
            if menu.plugin.is_some() {
                self.remote
                    .schedule(ui.ctx(), id, draft, menu.span.clone(), Some(item), "");
                out.response.request_focus();
                self.menu = None;
                return changed;
            }
            let caret = insert(draft, menu.span.clone(), &item.name, "1");
            out.state
                .cursor
                .set_char_range(Some(CCursorRange::one(CCursor::new(caret))));
            out.state.store(ui.ctx(), id);
            out.response.request_focus();
            self.menu = None;
            ui.ctx().request_repaint();
            return true;
        }
        if preview.is_some() {
            out.state.store(ui.ctx(), id);
        }
        // 鼠标按下时多行框先失焦，松开才产生 clicked，不能提前回收候选。
        // 切出窗口或使用隐藏窗口时 Response::has_focus 也会变为 false。
        // 仅当窗口内焦点真的移到其他控件时才退出补全。
        if ui.input(|i| i.focused)
            && !ui.memory(|m| m.has_focus(id))
            && !ui.rect_contains_pointer(results.inner_rect)
        {
            self.menu = None;
        }
        changed
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    #[test]
    fn lora_completion_original_insertion() -> anyhow::Result<()> {
        let tests: V =
            serde_json::from_str(include_str!("../../scripts/compat/lora-completion.json"))?;
        for t in list(&tests) {
            let prefix = text(&t["prefix"]);
            let mut draft = format!("{}{}", prefix, text(&t["suffix"]));
            let (span, q) = token(&draft, prefix.chars().count()).unwrap();
            assert_eq!(q, t["query"]);
            let item = Item::new(text(&t["file"])).unwrap();
            let lower = q.to_lowercase();
            assert_eq!(
                item.rank(&lower, &normalize(&lower)).is_some(),
                t["matches"]
            );
            let cursor = insert(&mut draft, span, &item.name, &remote::weights(&t["tips"]));
            assert_eq!(draft, t["result"]);
            assert_eq!(cursor, t["caret"].as_u64().unwrap() as usize);
        }
        println!(
            "rust_lora_completion cases={} queries=match inserts=match caret=match",
            list(&tests).len()
        );
        Ok(())
    }

    #[test]
    fn lora_completion_limits_collisions_and_duplicates() -> anyhow::Result<()> {
        let mut c = Completion::default();
        let meta: V = serde_json::from_str(include_str!(
            "../../scripts/compat/lora-completion-catalog.json"
        ))?;
        let id = Id::unique("test");
        let mut query = |s: &str| c.search(&meta, id, s, s.chars().count(), 5);
        assert_eq!(query("water").unwrap().hits.len(), 6);
        assert_eq!(query("<lora:water li").unwrap().hits.len(), 2);
        assert_eq!(query("<lora:Watercolor:1> water").unwrap().hits.len(), 5);
        for s in [
            "TWIN",
            "<lora:water:0.",
            "",
            "<lora:star:1>, ",
            "/noactivefilters",
        ] {
            assert!(query(s).is_none());
        }
        for path in [
            "../a.pt",
            "C:/a.pt",
            "a<b.ckpt",
            "a\nb.safetensors",
            ".../.pt",
        ] {
            assert!(Item::new(path).is_none());
        }
        assert!(linked(
            &json!({"inputs":[{"name":"new","widget":{"name":"text"},"link":0}]})
        ));
        assert!(!linked(&json!({"inputs":[{"name":"lora_stack","link":1}]})));
        assert!(c.search(&meta, id, "<lora:water:0.7>", 10, 5).is_none());
        let files = (0..20000)
            .map(|i| format!("style-{i}.pt"))
            .collect::<Vec<_>>();
        let big = json!({"LoraLoader":{"input":{"required":{"lora_name":[files]}}}});
        let mut c = Completion::default();
        let hits = c.search(&big, id, "style-195", 9, 0).unwrap().hits;
        assert_eq!(hits.len(), 100);
        assert_eq!(hits[0], 195);
        println!("large_catalog=20000 visible_limit=100 first=exact");
        Ok(())
    }
}

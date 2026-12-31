//! 属性面板的本地筛选。只改变普通参数行的可见性，不复制完整提示词，
//! 不参与输入端口排序、控件寻址、序列化或执行图编译。
use super::*;

#[derive(Default)]
pub(super) struct Filter {
    owner: Option<egui::Id>,
    pub(super) open: bool,
    focus_next: bool,
    had_focus: bool,
    query: String,
    input: Option<egui::Id>,
    // 编辑命中行时临时保留其原始字段位置。
    editing: Option<usize>,
    pub(super) shown: usize,
}

/// 查找命中的是可编辑值时，首个按键可能使新值不再匹配当前查询。
/// 两种面板必须沿用同一焦点规则，直到用户离开当前文本框或数字框。
pub(super) fn editing(ui: &Ui, name: &str) -> bool {
    let id = ui.scope_id();
    ui.memory(|m| {
        m.has_focus(id.with(("string", name))) || m.has_focus(id.with("numeric").with("edit"))
    })
}

impl Filter {
    pub(super) fn start(&mut self, value: String) {
        *self = Self {
            open: true,
            query: value,
            ..Self::default()
        };
    }

    pub(super) fn focused(&self, ctx: &egui::Context) -> bool {
        self.open && self.input.is_some_and(|id| ctx.memory(|m| m.has_focus(id)))
    }

    /// egui 在帧开始时可能已因 Escape 释放焦点，快捷键分发需要上一帧的归属。
    /// 在这里消费按键，防止 Esc 同时清空画布选区，或 Ctrl+Enter 在查找时提交。
    pub(super) fn intercept(&mut self, ctx: &egui::Context) -> bool {
        if !self.open || !(self.had_focus || self.focused(ctx)) {
            return false;
        }
        if ctx.input(|i| i.key_pressed(Key::Escape)) {
            ctx.input_mut(|i| {
                i.events.retain(|e| {
                    !matches!(
                        e,
                        egui::Event::Key {
                            key: Key::Escape,
                            pressed: true,
                            ..
                        }
                    )
                })
            });
            if let Some(id) = self.input {
                ctx.memory_mut(|m| m.surrender_focus(id));
            }
            *self = Self::default();
            return true;
        }
        ctx.input(|i| i.key_pressed(Key::Enter))
    }

    /// 切换标签、作用域或节点时丢弃旧条件，不将一次查找带入另一张表单。
    /// 标题行复用同一高度，收起时不挤占短窗口的控件空间。
    pub(super) fn header(&mut self, ui: &mut Ui, owner: egui::Id, enabled: bool) -> bool {
        if !enabled || self.owner.is_some_and(|id| id != owner) {
            *self = Self::default();
        }
        self.owner = Some(owner);
        self.shown = 0;
        let mut reset = false;
        ui.horizontal(|ui| {
            if !self.open {
                ui.heading("节点属性");
                if enabled
                    && ui
                        .button("查找参数")
                        .on_hover_text("搜索节点标题、参数名、标签、类型或值")
                        .clicked()
                {
                    self.open = true;
                    self.focus_next = true;
                }
            } else {
                self.input = Some(owner);
                // 让按钮先占据实际宽度，避免固定像素预留在缩放后反向撑大侧栏。
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    let close = ui.button("关闭").clicked();
                    let edit = ui.add(
                        egui::TextEdit::singleline(&mut self.query)
                            .id(owner)
                            .hint_text("查找参数名、类型或值")
                            .char_limit(256)
                            .desired_width(f32::INFINITY),
                    );
                    if std::mem::take(&mut self.focus_next) {
                        edit.request_focus();
                    }
                    self.had_focus = edit.has_focus();
                    reset = edit.changed();
                    if close {
                        edit.surrender_focus();
                        *self = Self::default();
                        reset = true;
                    }
                });
            }
        });
        if reset || !ui.ctx().egui_wants_keyboard_input() || self.focused(ui.ctx()) {
            self.editing = None;
        }
        reset
    }

    pub(super) fn pattern(&self) -> Option<Pattern> {
        let query = self.query.trim();
        if !self.open || query.is_empty() {
            return None;
        }
        Some(Pattern::new(query))
    }

    pub(super) fn test(&self, title: &str) -> Option<Pattern> {
        self.pattern().filter(|pattern| !pattern.matches(title))
    }

    pub(super) fn visible(&self, i: usize) -> bool {
        self.editing == Some(i)
    }
    pub(super) fn finish(&mut self, shown: usize, editing: Option<usize>) {
        self.shown = shown;
        self.editing = editing;
    }
}

/// 与原版搜索的短词阈值对齐。UTF-16 单元匹配浏览器的字符串下标。
/// 每次编辑的代价为 1 / 词长，每个起点偏移代价 0.01，总预算 0.30。
/// 乘以 100 × 词长后全部使用整数，避免临界点浮点误差。
pub(super) struct Pattern {
    folded: String,
    units: Vec<u16>,
}

impl Pattern {
    fn new(query: &str) -> Self {
        let folded = query.to_lowercase();
        let units = folded.encode_utf16().collect();
        Self { folded, units }
    }

    pub(super) fn matches(&self, candidate: &str) -> bool {
        let n = self.units.len();
        if candidate.is_empty() || n == 0 {
            return false;
        }
        if n > 32 {
            // 长查询使用完整子串，避免分段匹配误中只共享词头的模型名。
            return candidate.to_lowercase().contains(&self.folded);
        }
        let budget = n * 30;
        let mut row = [0usize; 33];
        for (j, d) in row[..=n].iter_mut().enumerate() {
            *d = j * 100;
        }
        // 最多跳过 30 个单元，再加词长和可容忍的插入数。即使正文很长，
        // 也只扫描可能命中的前缀。使用一行编辑距离，开销与整篇正文长度无关。
        let mut buf = [0u16; 2];
        for (i, unit) in candidate
            .chars()
            .flat_map(char::to_lowercase)
            .flat_map(|c| {
                let len = c.encode_utf16(&mut buf).len();
                buf.into_iter().take(len)
            })
            .take(30 + n + budget / 100)
            .enumerate()
        {
            let mut prev = row[0];
            row[0] = (i + 1) * n;
            let mut best = row[0];
            for (j, &expected) in self.units.iter().enumerate() {
                let old = row[j + 1];
                row[j + 1] =
                    (prev + usize::from(unit != expected) * 100).min(old.min(row[j]) + 100);
                best = best.min(row[j + 1]);
                prev = old;
            }
            if row[n] <= budget {
                return true;
            }
            if best > budget {
                break;
            }
        }
        false
    }

    /// 组合框按实际选中项搜索，不扫描候选目录。对象和数组不序列化为 JSON，
    /// 以免隐藏字段、文件元数据或内部配置出现在查找路径中。
    pub(super) fn field(&self, name: &str, label: &str, spec: &V, value: &V) -> bool {
        let kind = if spec[0].is_array() || spec[0] == "COMBO" {
            "combo"
        } else {
            match text(&spec[0]) {
                "INT" | "FLOAT" => "number",
                "BOOLEAN" => "toggle",
                "STRING" if spec[1]["multiline"] == true => "customtext",
                "STRING" => "text",
                other => other,
            }
        };
        [name, label, text(&spec[1]["label"]), kind, text(&spec[0])]
            .iter()
            .any(|s| self.matches(s))
            || match value {
                V::String(s) => self.matches(s),
                V::Number(_) | V::Bool(_) => self.matches(&value.to_string()),
                _ => false,
            }
    }
}

#[cfg(test)]
mod checks {
    use super::*;
    use crate::app::tests::{gesture, text_control, tick};
    use egui::{Context, Event as Input, Modifiers};

    fn press(ctx: &Context, a: &mut App, key: Key, modifiers: Modifiers) {
        tick(
            ctx,
            a,
            vec![Input::Key {
                key,
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers,
            }],
        );
        tick(
            ctx,
            a,
            vec![Input::Key {
                key,
                physical_key: None,
                pressed: false,
                repeat: false,
                modifiers,
            }],
        );
    }

    #[test]
    fn parameter_query_visible_edit_and_undo() -> Result<()> {
        let doc = parse(include_str!("../../examples/saved-controls.json"))?;
        let ctx = Context::default();
        let mut a = App::new(doc.clone(), None, String::new());
        a.inspect_node("2")?;
        for _ in 0..3 {
            tick(&ctx, &mut a, vec![]);
        }
        let button = text_control(&ctx, &mut a, "查找参数", 1100.);
        gesture(&ctx, &mut a, button, button);
        assert!(a.param_filter.focused(&ctx));
        tick(&ctx, &mut a, vec![Input::Text("主体动作".into())]);
        assert_eq!(a.param_filter.shown, 1);
        assert_eq!(a.doc, doc);
        let label = text_control(&ctx, &mut a, "按时间顺序", 1100.);
        gesture(&ctx, &mut a, label, label);
        press(&ctx, &mut a, Key::A, Modifiers::COMMAND);
        tick(&ctx, &mut a, vec![Input::Text("更换".into())]);
        tick(&ctx, &mut a, vec![Input::Text("文本".into())]);
        let row = &a.doc["nodes"][1]["widgets_values"];
        assert_eq!(row[2], "更换文本");
        assert_eq!(row[1], doc["nodes"][1]["widgets_values"][1]);
        assert_eq!(row[6], json!(9007199254740993u64));
        assert_eq!(a.param_filter.shown, 1);
        let close = text_control(&ctx, &mut a, "关闭", 1100.);
        gesture(&ctx, &mut a, close, close);
        assert!(!a.param_filter.open);
        while !a.undo.is_empty() {
            a.history(false);
        }
        assert_eq!(a.doc, doc);
        Ok(())
    }

    #[test]
    fn parameter_query_title_escape_and_owner() -> Result<()> {
        let mut doc = parse(include_str!("../../examples/saved-controls.json"))?;
        doc["nodes"][0]["title"] = json!("合并样片");
        let ctx = Context::default();
        let mut a = App::new(doc.clone(), None, String::new());
        a.inspect_node("1")?;
        for _ in 0..3 {
            tick(&ctx, &mut a, vec![]);
        }
        let rows = a.param_filter.shown;
        assert_eq!(rows, 8);
        let button = text_control(&ctx, &mut a, "查找参数", 1100.);
        gesture(&ctx, &mut a, button, button);
        tick(&ctx, &mut a, vec![Input::Text("合并样片".into())]);
        assert_eq!(a.param_filter.shown, rows);
        press(&ctx, &mut a, Key::Escape, Modifiers::NONE);
        assert!(!a.param_filter.open);
        assert_eq!(a.canvas.selected, vec![0]);
        a.filter_parameters("not_a_field_here".into());
        tick(&ctx, &mut a, vec![]);
        assert_eq!(a.param_filter.shown, 0);
        a.inspect_node("2")?;
        tick(&ctx, &mut a, vec![]);
        assert!(!a.param_filter.open);
        assert_eq!(a.param_filter.shown, 8);
        assert_eq!(a.doc, doc);
        assert!(a.undo.is_empty());
        Ok(())
    }

    #[test]
    fn parameter_query_threshold_and_scalar_kinds() {
        assert!(Pattern::new("samplr").matches("sampler"));
        assert!(!Pattern::new("abc").matches("axc"));
        for offset in [0, 30, 31, 100] {
            assert_eq!(
                Pattern::new("晴天").matches(&("a".repeat(offset) + "晴天")),
                offset <= 30
            );
        }
        assert!(Pattern::new("⛄").matches("❄️⛄"));
        assert!(Pattern::new("strength").field("weight", "Strength", &V::Null, &V::Null));
        assert!(Pattern::new("toggle").field("flag", "", &json!(["BOOLEAN"]), &json!(true)));
        assert!(!Pattern::new("secret").field(
            "field",
            "",
            &json!([["secret", "public"]]),
            &json!("public")
        ));
        assert!(!Pattern::new("secret").field("field", "", &V::Null, &json!({"hidden":"secret"})));
        assert!(Pattern::new("9007199254740993").field(
            "seed",
            "",
            &V::Null,
            &json!(9007199254740993u64)
        ));
    }

    /// 同一份样例也由 scripts/compat/parameter-search.mjs 送给已安装的原版
    /// searchWidgetsAndNodes。保留原顺序，命中标题时返回完整表单。
    #[test]
    fn parameter_query_original_frontend_cases() -> Result<()> {
        let data: V =
            serde_json::from_str(include_str!("../../scripts/compat/parameter-search.json"))?;
        let cases = data["cases"].as_object().unwrap();
        for (q, expected) in cases {
            let mut f = Filter::default();
            f.start(q.clone());
            let filter = f.test(text(&data["title"]));
            let names: Vec<_> = list(&data["fields"])
                .iter()
                .filter(|row| {
                    filter.as_ref().is_none_or(|p| {
                        p.field(
                            text(&row["name"]),
                            text(&row["label"]),
                            &row["spec"],
                            &row["value"],
                        )
                    })
                })
                .map(|row| text(&row["name"]))
                .collect();
            assert_eq!(json!(names), *expected, "{q}");
        }
        println!(
            "rust_search_widgets cases={} fields={} ordered=match",
            cases.len(),
            list(&data["fields"]).len()
        );
        Ok(())
    }

    /// 只按字段名定位。不要输出本地文件名、节点标题、提示词、输入路径或参数值。
    #[test]
    #[ignore = "需要本地工作流目录，只读检查五种离线表单"]
    fn parameter_query_local_workflows() -> Result<()> {
        let path = std::env::var_os("BETTER_CUI_TEXT_WORKFLOWS").context("需要工作流目录")?;
        let cases = [
            ("MossJSONPage", "layout_override"),
            ("H3ConcatManifest", "delete_sources"),
            ("MMAudioTimelineSampler", "steps"),
            ("MMAudioMuxToSource", "audio_bitrate"),
            ("DanbooruGalleryNode", "random_count"),
        ];
        let mut seen = [0; 5];
        let mut files = 0;
        for entry in std::fs::read_dir(path)? {
            let path = entry?.path();
            if !path
                .extension()
                .is_some_and(|s| s.eq_ignore_ascii_case("json"))
            {
                continue;
            }
            files += 1;
            let doc = crate::graph::load(&path)?;
            for n in list(&doc["nodes"]) {
                let Some(index) = cases.iter().position(|(class, _)| n["type"] == *class) else {
                    continue;
                };
                let mut a = App::new(doc.clone(), None, String::new());
                a.inspect_node(&key(&n["id"]))?;
                let ctx = Context::default();
                for _ in 0..3 {
                    tick(&ctx, &mut a, vec![]);
                }
                let before = a.param_filter.shown;
                a.filter_parameters(cases[index].1.into());
                for _ in 0..2 {
                    tick(&ctx, &mut a, vec![]);
                }
                println!(
                    "form={} before={} filtered={}",
                    cases[index].0, before, a.param_filter.shown
                );
                assert!(before > 1);
                assert_eq!(a.param_filter.shown, 1);
                assert!(a.doc == doc && a.undo.is_empty() && a.serial == 0);
                seen[index] += 1;
            }
        }
        assert!(seen.iter().all(|&count| count > 0));
        println!(
            "local_files={files} filtered_forms={} unchanged=true submitted=0",
            seen.iter().sum::<usize>()
        );
        Ok(())
    }
}

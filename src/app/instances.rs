//! 从底栏按实例进入子图。预览、进度和分支执行用完整的实例链寻址，
//! 编辑仍作用于共享定义。菜单不解析图片，不排队，不写入工作流。
use super::*;
use std::collections::HashMap;

const MAX_PATHS: usize = 1024;

pub(super) struct Instance {
    pub(super) path: String,
    pub(super) title: String,
}

#[derive(Default)]
pub(super) struct Listing {
    pub(super) by_def: Vec<Vec<Instance>>,
    pub(super) limited: bool,
}

/// 仅在菜单打开时枚举。共享定义形成有向图，不能用全局 visited 吞掉另一个
/// 父实例的路径；按当前祖先链判环，同时限制展开总量和异常长的自定义 ID。
fn listing(doc: &V) -> Listing {
    listing_from(doc, None, "", |_, _| true)
}

/// 运行检查从当前实例向下查找，不能把同一定义的兄弟实例带进来。
/// 底栏仍列出禁用的实例，便于用户进入修改。两处共享路径限制和判环逻辑。
pub(super) fn listing_from(
    doc: &V,
    start: Option<usize>,
    base: &str,
    include: impl Fn(&V, &str) -> bool,
) -> Listing {
    let defs = subgraphs(doc);
    let mut index = HashMap::new();
    for (i, def) in defs.iter().enumerate() {
        if let Some(id) = def["id"].as_str() {
            index.entry(id).and_modify(|v| *v = None).or_insert(Some(i));
        }
    }
    let mut out = Listing {
        by_def: (0..defs.len()).map(|_| Vec::new()).collect(),
        limited: false,
    };
    // 每个定义只扫描一次，避免大量实例共享同一大画布时反复遍历内部普通节点。
    let children = |g: &V| {
        list(&g["nodes"])
            .iter()
            .enumerate()
            .filter_map(|(i, n)| index.get(text(&n["type"])).map(|def| (i, *def)))
            .collect::<Vec<_>>()
    };
    let nested: Vec<_> = defs.iter().map(children).collect();
    let roots = children(graph(doc, start));
    let depth = base.matches(':').count();
    let mut stack = vec![(start, roots.iter(), base.to_owned())];
    let mut left = MAX_PATHS;
    while let Some((scope, iter, prefix)) = stack.last_mut() {
        let Some(&(idx, child)) = iter.next() else {
            stack.pop();
            continue;
        };
        if left == 0 {
            out.limited = true;
            break;
        }
        left -= 1;
        let Some(child) = child else {
            out.limited = true;
            continue;
        };
        let n = &graph(doc, *scope)["nodes"][idx];
        let id = key(&n["id"]);
        if n["id"].is_null() || id.is_empty() || id.contains(':') || prefix.len() + id.len() > 2048
        {
            out.limited = true;
            continue;
        }
        let path = format!("{prefix}{id}");
        if !include(n, &path) {
            continue;
        }
        if depth + stack.len() > 24 || stack.iter().any(|s| s.0 == Some(child)) {
            out.limited = true;
            continue;
        }
        let title = n["title"]
            .as_str()
            .filter(|s| !s.is_empty())
            .unwrap_or(text(&defs[child]["name"]));
        stack.push((Some(child), nested[child].iter(), format!("{path}:")));
        out.by_def[child].push(Instance {
            path,
            title: title.chars().take(96).collect(),
        });
    }
    out
}

/// BTreeMap 已按完整执行 ID 排序。只找前缀所在的第一个键，
/// 末尾的冒号用于区分 #1 和 #10，嵌套实例的结果也计入外层。
fn has_output<T>(map: &BTreeMap<String, T>, prefix: &str) -> bool {
    map.range(prefix.to_owned()..)
        .next()
        .is_some_and(|(k, _)| k.starts_with(prefix))
}

impl App {
    pub(super) fn scope_label(&self, ui: &mut Ui) {
        let name = text(&self.g()["name"]);
        let suffix = self
            .canvas
            .prefix
            .as_deref()
            .and_then(|v| v.strip_suffix(':'))
            .map(|v| format!("#{v}"))
            .unwrap_or_else(|| "仅定义".into());
        // 限制长标题与嵌套路径占用的横向空间，保证窄窗口仍有菜单和返回入口。
        let full = format!("{suffix} · {name}");
        ui.add_sized(
            [ui.available_width().min(196.), 22.],
            egui::Label::new(RichText::new(&full).color(BLUE)).truncate(),
        )
        .on_hover_text(full);
    }

    pub(super) fn instance_menu(&mut self, ui: &mut Ui) {
        let menu = ui.menu_button("子图", |ui| {
            let listing = listing(&self.doc);
            let mut choice = None;
            ui.set_width(326.);
            ui.weak("选择实例查看预览和运行分支");
            ui.separator();
            egui::ScrollArea::vertical()
                .max_height(364.)
                .show(ui, |ui| {
                    for (i, paths) in listing.by_def.iter().enumerate() {
                        let def = &subgraphs(&self.doc)[i];
                        let name = def["name"]
                            .as_str()
                            .filter(|s| !s.is_empty())
                            .unwrap_or("未命名子图");
                        if i > 0 {
                            ui.separator();
                        }
                        ui.horizontal(|ui| {
                            ui.add_sized(
                                [206., 22.],
                                egui::Label::new(RichText::new(name).strong()).truncate(),
                            )
                            .on_hover_text(name);
                            if ui
                                .small_button("仅编辑定义")
                                .on_hover_text("不绑定实例，不显示实例预览")
                                .clicked()
                            {
                                choice = Some((i, None));
                            }
                        });
                        for item in paths {
                            let prefix = format!("{}:", item.path);
                            let current = self.canvas.prefix.as_deref() == Some(prefix.as_str());
                            let state = if self.active.starts_with(&prefix) {
                                " · 执行中"
                            } else if has_output(&self.gallery.nodes, &prefix)
                                || has_output(&self.gallery.text, &prefix)
                            {
                                " · 有预览"
                            } else {
                                ""
                            };
                            let label = format!("#{}{}  {}", item.path, state, item.title);
                            let row = ui
                                .add_sized(
                                    [ui.available_width(), 26.],
                                    Button::selectable(current, &label).truncate(),
                                )
                                .on_hover_text(format!("{label}\n修改内部节点会影响所有共享实例"));
                            self.instance_hit(&item.path, row.rect.center());
                            if row.clicked() {
                                choice = Some((i, Some(item.path.clone())));
                            }
                        }
                    }
                    if listing.limited {
                        ui.weak("部分路径过深、重复或无效，可从父图逐层进入。");
                    }
                });
            if let Some((i, path)) = choice {
                if let Some(path) = path {
                    let id = subgraphs(&self.doc)[i]["id"].clone();
                    if let Err(e) = self.enter_instance(ui.ctx(), &path, &id) {
                        self.status = e.to_string();
                    }
                } else {
                    self.end_inline(ui.ctx());
                    self.navigate(Some(i));
                    self.status = "仅编辑定义 · 修改会影响所有共享实例".into();
                }
                ui.close();
            }
        });
        self.instance_hit("", menu.response.rect.center());
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::tests::{gesture, text_control, tick};
    use egui::{ColorImage, Context};
    const SAMPLE: &str = include_str!("../../examples/instances.json");

    /// 点击实际菜单而非直接改 prefix。菜单独立弹层需要第二帧稳定位置。
    fn choose(ctx: &Context, app: &mut App, item: &str) {
        for label in ["子图", item] {
            for _ in 0..3 {
                tick(ctx, app, vec![]);
            }
            let at = text_control(ctx, app, label, 0.);
            gesture(ctx, app, at, at);
        }
    }

    #[test]
    fn instance_menu_click_and_switch() -> Result<()> {
        let ctx = Context::default();
        let doc = parse(SAMPLE)?;
        let mut app = App::new(doc.clone(), None, String::new());
        for _ in 0..3 {
            tick(&ctx, &mut app, vec![]);
        }
        let root = (app.canvas.zoom, app.canvas.offset);
        app.gallery.insert(
            &ctx,
            "11:6".into(),
            ColorImage::filled([64, 48], C::BLUE),
            None,
            false,
        );
        choose(&ctx, &mut app, "#11 · 有预览");
        assert_eq!(app.canvas.prefix.as_deref(), Some("11:"));
        let id = app.canvas.preview_key(&app.g()["nodes"][0]).unwrap();
        assert_eq!(id, "11:6");
        assert!(app.gallery.nodes.contains_key(&id));
        app.active = "10:7".into();
        choose(&ctx, &mut app, "#10 · 执行中");
        assert_eq!(app.canvas.prefix.as_deref(), Some("10:"));
        assert_eq!(app.parents.len(), 1);
        assert!(
            !app.gallery
                .nodes
                .contains_key(&app.canvas.preview_key(&app.g()["nodes"][0]).unwrap())
        );
        app.back();
        assert_eq!((app.canvas.zoom, app.canvas.offset), root);
        assert_eq!(app.canvas.selected, [5]);
        choose(&ctx, &mut app, "仅编辑定义");
        assert_eq!((app.sub, app.canvas.prefix.as_deref()), (Some(0), None));
        assert!(app.doc == doc && app.undo.is_empty());
        Ok(())
    }

    #[test]
    fn instance_nested_paths_and_stale_history() -> Result<()> {
        let ctx = Context::default();
        let raw = parse(SAMPLE)?;
        let (nested, _) = crate::subgraph::pack(&raw, Some(0), &[0, 1], &Default::default())?;
        let mut app = App::new(nested.clone(), None, String::new());
        let paths = listing(&app.doc);
        let id = subgraphs(&app.doc)[1]["id"].clone();
        assert_eq!(paths.by_def[1].len(), 2);
        let a = &paths.by_def[1][0].path;
        let b = &paths.by_def[1][1].path;
        assert!(a.starts_with("10:") && b.starts_with("11:"));
        app.enter_instance(&ctx, b, &id)?;
        assert_eq!(app.parents.len(), 2);
        let old = app.canvas.prefix.clone();
        assert!(app.enter_instance(&ctx, a, &json!("wrong")).is_err());
        assert!(app.enter_instance(&ctx, "10:999", &id).is_err());
        assert_eq!(app.canvas.prefix, old);
        app.enter_instance(&ctx, a, &id)?;
        app.back();
        assert_eq!(app.canvas.prefix.as_deref(), Some("10:"));
        app.back();
        assert_eq!(app.canvas.prefix.as_deref(), Some(""));
        // 文档历史中去掉一个实例，定义仍被另一个引用。
        let mut previous = nested;
        delete(&mut previous, &[6]);
        app.undo.push(previous);
        app.enter_instance(&ctx, b, &id)?;
        app.history(false);
        assert_eq!(app.sub, Some(1));
        assert!(app.canvas.prefix.is_none() && app.parents.is_empty());
        Ok(())
    }

    #[test]
    fn instance_list_cycle_and_limit() {
        let mut doc = json!({"nodes":[{"id":1,"type":"a"},{"id":10,"type":"a"}],"definitions":{"subgraphs":[
            {"id":"a","nodes":[{"id":2,"type":"a"}]},{"id":"unused","nodes":[]}] }});
        let listed = listing(&doc);
        assert!(listed.limited && listed.by_def[1].is_empty());
        assert_eq!(listed.by_def[0].len(), 2);
        let m = BTreeMap::from([("10:4".to_string(), true)]);
        assert!(!has_output(&m, "1:") && has_output(&m, "10:"));
        doc["nodes"] = V::Array(
            (0..MAX_PATHS + 1)
                .map(|i| json!({"id":i,"type":"a"}))
                .collect(),
        );
        graph_mut(&mut doc, Some(0))["nodes"] = json!([]);
        let listed = listing(&doc);
        assert!(listed.limited);
        assert_eq!(listed.by_def[0].len(), MAX_PATHS);
    }

    /// 只在内存中检查本地用户图。导航、返回和逐段打开必须得到同一个执行前缀。
    #[test]
    fn instance_local_navigation() -> Result<()> {
        let Some(dir) = std::env::var_os("BETTER_CUI_TEXT_WORKFLOWS") else {
            return Ok(());
        };
        let ctx = Context::default();
        let (mut docs, mut count, mut nested) = (0, 0, 0);
        for item in std::fs::read_dir(dir)? {
            let p = item?.path();
            if p.extension()
                .is_none_or(|s| !s.eq_ignore_ascii_case("json"))
            {
                continue;
            }
            let d = load(&p)?;
            let mut app = App::new(d.clone(), None, String::new());
            let menu = listing(&d);
            ensure!(!menu.limited, "本地工作流路径不完整");
            for (i, items) in menu.by_def.iter().enumerate() {
                for item in items {
                    app.enter_instance(&ctx, &item.path, &subgraphs(&d)[i]["id"])?;
                    ensure!(
                        app.sub == Some(i) && app.canvas.prefix == Some(format!("{}:", item.path)),
                        "实例未定位"
                    );
                    nested += usize::from(app.parents.len() > 1);
                    while app.sub.is_some() {
                        app.back();
                    }
                    ensure!(
                        app.canvas.prefix.as_deref() == Some("") && app.parents.is_empty(),
                        "主图未还原"
                    );
                    count += 1;
                }
            }
            ensure!(app.doc == d && app.undo.is_empty(), "导航更改了工作流");
            docs += 1;
        }
        println!("instance_local files={docs} paths={count} nested={nested} writes=0 submitted=0");
        Ok(())
    }
}

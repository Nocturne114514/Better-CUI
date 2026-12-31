//! 用实际侧栏点击和键盘事件检查位置下标、标题顺序、撤销和选区隔离。
use super::*;
use crate::app::tests::{gesture, text_control, tick};
use egui::{Context, Event as Input, Modifiers};

fn sample() -> Result<(App, Context)> {
    let mut a = App::new(
        parse(include_str!("../../../examples/parameter-groups.json"))?,
        None,
        String::new(),
    );
    let ctx = Context::default();
    a.inspect_all();
    for _ in 0..3 {
        tick(&ctx, &mut a, vec![]);
    }
    Ok((a, ctx))
}

fn click(ctx: &Context, a: &mut App, label: &str) {
    let at = text_control(ctx, a, label, 1100.);
    gesture(ctx, a, at, at);
}

fn press(ctx: &Context, a: &mut App, key: Key, modifiers: Modifiers) {
    for pressed in [true, false] {
        tick(
            ctx,
            a,
            vec![Input::Key {
                key,
                physical_key: None,
                pressed,
                repeat: false,
                modifiers,
            }],
        );
    }
}

#[test]
fn section_browser_order_and_fields() -> Result<()> {
    let (mut a, ctx) = sample()?;
    let original = a.doc.clone();
    let cases: V = serde_json::from_str(include_str!(
        "../../../scripts/compat/parameter-groups.json"
    ))?;
    for case in list(&cases) {
        a.canvas.selected = list(&case["selection"])
            .iter()
            .map(|v| v.as_u64().unwrap() as usize - 1)
            .collect();
        a.sections.all = a.canvas.selected == [0, 1, 2];
        a.filter_parameters(text(&case["query"]).into());
        tick(&ctx, &mut a, vec![]);
        let found: Vec<_> = a
            .sections
            .cache
            .as_ref()
            .unwrap()
            .iter()
            .map(|g| json!([g.idx + 1, g.slots]))
            .collect();
        assert_eq!(json!(found), case["matches"], "{}", case["query"]);
        assert_eq!(a.doc, original);
    }
    println!(
        "rust_group_search cases={} groups=3 ordered=match",
        list(&cases).len()
    );
    Ok(())
}

#[test]
fn section_toggle_locate_and_details() -> Result<()> {
    let (mut a, ctx) = sample()?;
    a.canvas.selected = vec![2, 0];
    assert_eq!(a.param_filter.shown, 0);
    click(&ctx, &mut a, "展开全部");
    assert_eq!(a.param_filter.shown, 24);
    click(&ctx, &mut a, "全部折叠");
    assert_eq!(a.param_filter.shown, 0);
    click(&ctx, &mut a, "已选 2");
    assert!(!a.sections.all);
    assert_eq!(a.sections.groups, 2);
    click(&ctx, &mut a, "傍晚");
    assert_eq!(a.param_filter.shown, 8);
    click(&ctx, &mut a, "定位");
    assert_eq!(a.canvas.selected, [2, 0]);
    let center = crate::canvas::bounds(&a.g()["nodes"][2]).center();
    assert!(a.canvas.world(a.canvas.center).distance(center) < 0.01);
    click(&ctx, &mut a, "查找参数");
    tick(&ctx, &mut a, vec![Input::Text("车站".into())]);
    assert_eq!(a.sections.groups, 1);
    press(&ctx, &mut a, Key::Escape, Modifiers::NONE);
    assert_eq!(a.sections.groups, 2);
    assert_eq!(a.param_filter.shown, 8);
    click(&ctx, &mut a, "详情");
    assert_eq!(a.canvas.selected, [2]);
    assert!(a.undo.is_empty() && a.doc == a.saved);
    Ok(())
}

#[test]
fn section_edit_original_index_after_search() -> Result<()> {
    let (mut a, ctx) = sample()?;
    let doc = a.doc.clone();
    click(&ctx, &mut a, "查找参数");
    tick(&ctx, &mut a, vec![Input::Text("光线变化".into())]);
    assert_eq!(a.sections.groups, 2);
    let at = text_control(&ctx, &mut a, "路面的倒影", 1100.);
    gesture(&ctx, &mut a, at, at);
    press(&ctx, &mut a, Key::A, Modifiers::COMMAND);
    tick(&ctx, &mut a, vec![Input::Text("替换".into())]);
    tick(&ctx, &mut a, vec![Input::Text("内容".into())]);
    assert_eq!(a.sections.groups, 2);
    let mut changed = doc.clone();
    changed["nodes"][2]["widgets_values"][2] = json!("替换内容");
    changed["nodes"][2]["widgets_values_named"]["system_prompt"] = json!("替换内容");
    assert_eq!(a.doc, changed);
    click(&ctx, &mut a, "关闭");
    while !a.undo.is_empty() {
        a.history(false);
    }
    assert_eq!(a.doc, doc);
    Ok(())
}

#[test]
fn section_visibility_updates_and_catalog_reload() -> Result<()> {
    let (mut a, ctx) = sample()?;
    a.catalog = json!({"Fixture":{"input":{"required":{
        "main":["STRING",{}],"linked":["STRING",{}],"extra":["STRING",{"advanced":true}],
        "hidden":["STRING",{"hidden":true}]
    }}}});
    a.edit()["nodes"] = json!([{"id":5,"type":"Fixture","pos":[0,0],"size":[310,240],
        "inputs":[{"name":"linked","link":99,"widget":{"name":"linked"}}],"outputs":[],
        "widgets_values":["green","green","green","green"]}]);
    let doc = a.doc.clone();
    a.filter_parameters("green".into());
    tick(&ctx, &mut a, vec![]);
    assert_eq!(a.param_filter.shown, 1);
    click(&ctx, &mut a, "高级");
    assert_eq!(a.param_filter.shown, 2);
    let mut next = a.catalog.clone();
    next["Fixture"]["input"]["required"]["main"][1]["hidden"] = json!(true);
    a.event(&ctx, Event::Catalog(next));
    tick(&ctx, &mut a, vec![]);
    assert_eq!(a.param_filter.shown, 1);
    assert_eq!(a.doc, doc);
    Ok(())
}

/// 搜索词本身是数字，第一键覆盖旧值后也必须能继续输入。尤其不能
/// 让同名 seed 行接收余下的数字或经过浮点舍入。
#[test]
fn section_edit_number_keeps_focus() -> Result<()> {
    let (mut a, ctx) = sample()?;
    // 搜索框只输入前缀，指针必须点击下方显示完整数值的控件。
    a.filter_parameters("172".into());
    tick(&ctx, &mut a, vec![]);
    assert_eq!(a.param_filter.shown, 1);
    click(&ctx, &mut a, "1729");
    assert_eq!(a.sections.editing, Some((0, 6)));
    press(&ctx, &mut a, Key::A, Modifiers::COMMAND);
    tick(&ctx, &mut a, vec![Input::Text("9007199254".into())]);
    tick(&ctx, &mut a, vec![Input::Text("740993".into())]);
    tick(&ctx, &mut a, vec![]);
    let n = &a.doc["nodes"][0];
    assert_eq!(n["widgets_values"][6], json!(9007199254740993u64));
    assert_eq!(n["widgets_values_named"]["seed"], n["widgets_values"][6]);
    assert_eq!(a.doc["nodes"][1], a.saved["nodes"][1]);
    assert_eq!(a.doc["nodes"][2], a.saved["nodes"][2]);
    Ok(())
}

/// 一次枚举当前目录下的所有图。校验分组顺序、原槽位和全文档不变性，
/// 只输出数量，不记录命中的用户内容。切换图后必须重新建立分组。
#[test]
#[ignore = "需要指定节点快照与工作流目录"]
fn section_local_all_graphs() -> Result<()> {
    let root = std::env::var_os("BETTER_CUI_TEXT_WORKFLOWS").context("缺少工作流目录")?;
    let path = std::env::var_os("BETTER_CUI_IMPORT_CATALOG").context("缺少离线目录")?;
    let info: V = serde_json::from_slice(&std::fs::read(path)?)?;
    let (mut files, mut graphs, mut nodes, mut slots, mut matches) = (0, 0, 0, 0, 0);
    for entry in std::fs::read_dir(root)? {
        let path = entry?.path();
        if !path
            .extension()
            .is_some_and(|x| x.eq_ignore_ascii_case("json"))
        {
            continue;
        }
        let original = crate::graph::load(&path)?;
        let mut app = App::new(original.clone(), None, String::new());
        app.use_snapshot(info.clone())?;
        let ctx = Context::default();
        files += 1;
        for scope in std::iter::once(None).chain((0..subgraphs(&original).len()).map(Some)) {
            app.navigate(scope);
            app.inspect_all();
            app.param_filter = Default::default();
            for _ in 0..2 {
                tick(&ctx, &mut app, vec![]);
            }
            let expected = list(&app.g()["nodes"]).len();
            let groups = app.sections.cache.as_ref().unwrap();
            assert_eq!(groups.len(), expected);
            assert!(groups.iter().enumerate().all(|(i, g)| g.idx == i));
            nodes += groups.len();
            graphs += 1;
            let visible: Vec<_> = groups.iter().map(|g| g.slots.clone()).collect();
            slots += visible.iter().map(Vec::len).sum::<usize>();
            for query in ["seed", "number", "prompt"] {
                app.filter_parameters(query.into());
                for _ in 0..2 {
                    tick(&ctx, &mut app, vec![]);
                }
                let hits = app.sections.cache.as_ref().unwrap();
                assert!(hits.windows(2).all(|pair| pair[0].idx < pair[1].idx));
                assert!(
                    hits.iter()
                        .all(|g| g.slots.iter().all(|i| visible[g.idx].contains(i)))
                );
                matches += hits.len();
                assert!(app.doc == original && app.undo.is_empty() && app.serial == 0);
            }
        }
    }
    assert!(files > 0 && slots > 0 && matches > 0);
    println!(
        "group_audit files={files} graphs={graphs} nodes={nodes} slots={slots} queries_per_graph=3 matching_groups={matches} unchanged=true submitted=0"
    );
    Ok(())
}

/// 使用正式版字体和按钮内边距。只检查动画结束后的静止帧，不能靠
/// 反复把相机拉回目标来掩盖参数面板本身逐帧增宽。
#[test]
fn section_stable_viewport_at_multiple_dpi() -> Result<()> {
    for dpi in [1., 1.25, 1.5, 2.] {
        let mut cpu = crate::native::Cpu::new();
        let mut app = App::new(
            parse(include_str!("../../../examples/parameter-groups.json"))?,
            None,
            String::new(),
        );
        app.inspect_all();
        let mut time = 0.;
        for q in ["", "光线变化", "prompt"] {
            if !q.is_empty() {
                app.filter_parameters(q.into());
            }
            let mut width = None;
            for frame in 0..14 {
                time += 0.06;
                cpu.camera_frame_at_dpi(
                    &mut app,
                    time,
                    vec![],
                    [(1440. * dpi) as usize, (900. * dpi) as usize],
                    dpi,
                );
                if frame >= 4 {
                    let w = app.canvas.viewport.width();
                    assert!(w > 1050., "unexpected sidebar {w} dpi={dpi} query={q}");
                    assert_eq!(
                        *width.get_or_insert(w),
                        w,
                        "dpi={dpi} query={q} frame={frame}"
                    );
                }
            }
        }
    }
    println!("parameter_viewport dpi=4 scenes=3 frames=168 stable=true");
    Ok(())
}

//! 真实指针和键盘经过完整画布事件路径。外部工作流只在内存修改及撤销，
//! 打印汇总计数，浏览器对照单独使用本仓库的合成示例。
use super::tests::{gesture, tick};
use super::*;
use egui::{Context, Event as Input, Modifiers, pos2};

fn setup(options: V) -> Result<(Context, App)> {
    let ctx = Context::default();
    let mut app = App::new(
        parse(include_str!("../../examples/choices.json"))?,
        None,
        String::new(),
    );
    app.event(&ctx,Event::Catalog(json!({"ImageScaleBy":{"input":{"required":{"upscale_method":[options],"scale_by":["FLOAT",{}]}}}})));
    for _ in 0..3 {
        tick(&ctx, &mut app, vec![]);
    }
    Ok((ctx, app))
}
fn press(ctx: &Context, a: &mut App, key: Key) {
    for pressed in [true, false] {
        tick(
            ctx,
            a,
            vec![Input::Key {
                key,
                pressed,
                repeat: false,
                modifiers: Modifiers::NONE,
                physical_key: None,
            }],
        );
    }
}
#[test]
fn choice_arrows_and_center() -> Result<()> {
    let (ctx, mut a) = setup(json!(["nearest-exact", "bilinear", "area"]))?;
    let doc = a.doc.clone();
    let at = |x: f32| pos2(x + 941., 69.) * a.canvas.zoom + a.canvas.offset;
    let (left, center, right) = (at(24.), at(140.), at(286.));
    gesture(&ctx, &mut a, left, left);
    assert_eq!(a.doc["nodes"][6]["widgets_values"][0], "nearest-exact");
    gesture(&ctx, &mut a, left, left);
    assert!(a.undo.len() == 1 && a.widget.is_none());
    gesture(&ctx, &mut a, right, right);
    assert_eq!(a.doc, doc);
    gesture(&ctx, &mut a, center, center);
    assert!(a.choice_list.opened);
    press(&ctx, &mut a, Key::ArrowDown);
    assert_eq!(a.doc, doc);
    press(&ctx, &mut a, Key::Enter);
    assert!(a.widget.is_none());
    assert_eq!(a.doc["nodes"][6]["widgets_values"][0], "area");
    a.history(false);
    gesture(&ctx, &mut a, center, center);
    press(&ctx, &mut a, Key::Escape);
    assert!(a.widget.is_none() && a.doc == doc && a.redo.len() == 1);
    Ok(())
}

#[test]
fn choice_missing_search_and_type() -> Result<()> {
    let (ctx, mut a) = setup(json!((0..5000).collect::<Vec<_>>()))?;
    let doc = a.doc.clone();
    for side in [-1, 1] {
        a.action(Action::StepChoice(6, 0, side))?;
    }
    assert!(a.undo.is_empty() && a.doc == doc);
    let center = pos2(1081., 69.) * a.canvas.zoom + a.canvas.offset;
    gesture(&ctx, &mut a, center, center);
    tick(&ctx, &mut a, vec![Input::Text("4999".into())]);
    press(&ctx, &mut a, Key::Enter);
    assert_eq!(a.doc["nodes"][6]["widgets_values"][0], json!(4999));
    a.history(false);
    assert_eq!(a.doc, doc);
    // 已展开后重新接线也必须禁止修改备用值。
    a.edit()["nodes"][6]["inputs"][1]["link"] = json!(99);
    assert!(a.action(Action::StepChoice(6, 0, 1)).is_err());
    assert!(a.undo.is_empty());
    Ok(())
}

#[test]
fn choice_dynamic_and_legacy_types() {
    let spec = json!(["COMFY_DYNAMICCOMBO_V3",{"options":[{"key":"A"},{"key":"B"}]}]);
    assert_eq!(
        crate::controls::position(prompt::options(&spec), &spec, &json!("B")),
        Some(1)
    );
    let v = json!([1, "1", false]);
    assert_eq!(
        crate::controls::position(list(&v), &V::Null, &json!("1")),
        Some(1)
    );
    assert_eq!(
        crate::controls::position(list(&v), &V::Null, &json!("false")),
        Some(2)
    );
    assert_eq!(
        crate::controls::position(list(&v), &V::Null, &json!(1.0)),
        None
    );
    assert!(!crate::controls::single(
        "x",
        &json!([[1,2],{"disabled":true}]),
        &json!(1)
    ));
    assert!(!crate::controls::single("x", &json!([[1, 2]]), &json!([1])));
}
/// 只使用 /object_info 声明，不执行或保存任何外部工作流。
#[test]
fn choice_local_graphs() -> Result<()> {
    let Some(dir) = std::env::var_os("BETTER_CUI_TEXT_WORKFLOWS") else {
        return Ok(());
    };
    let cat = if let Ok(base) = std::env::var("BETTER_CUI_TEST_SERVER") {
        backend::catalog(&base)?
    } else {
        V::Null
    };
    let (mut missing, mut guarded) = (0, 0);
    let (mut count, mut changed, mut graphs, mut protected) = (0, 0, 0, 0);
    let mut a = App::new(empty_workflow(), None, String::new());
    a.catalog = cat;
    for entry in std::fs::read_dir(dir)? {
        let p = entry?.path();
        if !p
            .extension()
            .is_some_and(|ext| ext.eq_ignore_ascii_case("json"))
        {
            continue;
        }
        let doc = load(&p)?;
        a.doc = doc.clone();
        for sub in std::iter::once(None).chain((0..subgraphs(&doc).len()).map(Some)) {
            a.sub = sub;
            graphs += 1;
            for (idx, n) in list(&graph(&doc, sub)["nodes"]).iter().enumerate() {
                let meta = crate::controls::editor_meta(n, &a.catalog);
                let fields = prompt::names(n, meta);
                let dynamic = crate::dynamic::enabled(meta);
                let vhs = n["type"] == crate::vhs::COMBINE;
                let rs =
                    crate::controls::choices(n, meta, subgraphs(&doc), &a.catalog, &fields, None);
                for (j, key) in fields.iter().enumerate() {
                    if list(&n["inputs"])
                        .iter()
                        .any(|p| !p["link"].is_null() && p["widget"]["name"] == *key)
                    {
                        assert!(!rs.iter().any(|(k, _, _)| *k == j));
                        protected += 1;
                    }
                }
                for (j, choice, _) in rs {
                    count += 1;
                    let side = if choice.neighbor(1).is_some() { 1 } else { -1 };
                    if choice.index.is_none() {
                        missing += 1;
                    }
                    if let Err(error) = a.action(Action::StepChoice(idx, j, side)) {
                        // 只允许既有接线或不兼容时间线触发的保护，其他错误直接判为失败。
                        match error.to_string().as_str() {
                            "请先断开受动态选项影响的输入连线" => {
                                println!("blocked=dynamic_input")
                            }
                            "请先断开受视频格式切换影响的输入连线"
                            | "请先断开类型发生变化的视频格式输入" => {
                                println!("blocked=video_input")
                            }
                            "导演台参数受上游输入控制" => {
                                println!("blocked=director_input")
                            }
                            "该任务需要另一种时间线，请用原版切换" => {
                                println!("blocked=director_timeline")
                            }
                            _ => panic!(
                                "unexpected choice error, director={} dynamic={} vhs={} bytes={}",
                                crate::director::known(n),
                                dynamic,
                                vhs,
                                error.to_string().len()
                            ),
                        }
                        assert!(a.doc == doc && a.undo.is_empty());
                        guarded += 1;
                        continue;
                    }
                    if choice.neighbor(side).is_none() {
                        assert!(a.doc == doc && a.undo.is_empty());
                        continue;
                    }
                    assert!(a.doc != doc);
                    a.history(false);
                    assert!(a.doc == doc && a.sub == sub && a.undo.is_empty());
                    changed += 1;
                }
            }
        }
    }
    println!(
        "choice_local graphs={graphs} available={count} edited_undone={changed} missing={missing} guarded={guarded} linked_widgets_excluded={protected} submitted=0"
    );
    Ok(())
}

#[test]
fn choice_browser_bridge() -> Result<()> {
    let Some(dir) = std::env::var_os("BETTER_CUI_CHOICE_CASES") else {
        return Ok(());
    };
    let dir = PathBuf::from(dir);
    let cases: V = serde_json::from_slice(&std::fs::read(dir.join("input.json"))?)?;
    let catalog = crate::compat::read_catalog(&dir.join("catalog.json"))?;
    let mut a = App::new(empty_workflow(), None, String::new());
    a.catalog = catalog;
    let mut results = vec![];
    for c in list(&cases) {
        let doc = validate(c["doc"].clone())?;
        a.doc = doc.clone();
        let i = list(&a.doc["nodes"])
            .iter()
            .position(|n| key(&n["id"]) == key(&c["id"]))
            .context("节点缺失")?;
        let node = &a.doc["nodes"][i];
        let fields = prompt::names(node, crate::controls::editor_meta(node, &a.catalog));
        let j = fields
            .iter()
            .position(|k| k == &c["field"])
            .context("参数缺失")?;
        a.action(Action::StepChoice(
            i,
            j,
            c["steps"].as_i64().unwrap() as i32,
        ))?;
        results.push(json!({"doc":a.doc,"api":prompt::export_graph(&a.doc,&a.catalog)?}));
        a.history(false);
        assert!(a.doc == doc);
    }
    write_new_json(&dir.join("result.json"), &V::Array(results))?;
    Ok(())
}

/// 模拟原版重存后的紧凑端口。行位置来自真实字体排版，验证一次点击、
/// 一次撤销，且不会为未接线的控件添加端口或重排循环输入。
#[test]
fn loop_ports_cache_toggle_and_undo() -> Result<()> {
    let cat = crate::graph::loop_ports::tests::catalog();
    let api = json!({"1":{"class_type":"Values","inputs":{}},
        "2":{"class_type":"StartLoop","inputs":{"mode":"List","mode.list":["1",0],"cache_iterations":false}}});
    let mut doc = crate::api_import::restore(&api, &cat)?;
    let n = &mut doc["nodes"][1];
    n["inputs"]
        .as_array_mut()
        .unwrap()
        .retain(|p| p["widget"].is_null());
    doc["links"][0][4] = json!(2);
    verify_links(&doc)?;
    let ctx = Context::default();
    let mut a = App::new(doc.clone(), None, String::new());
    a.event(&ctx, Event::Catalog(cat.clone()));
    for _ in 0..3 {
        tick(&ctx, &mut a, vec![]);
    }
    let at = super::tests::text_control(&ctx, &mut a, "cache_iterations", 0.);
    gesture(&ctx, &mut a, at, at);
    let mut expected = doc.clone();
    expected["nodes"][1]["widgets_values"][1] = json!(true);
    assert_eq!(a.doc, expected);
    assert!(a.widget.is_none() && a.undo.len() == 1);
    a.history(false);
    assert_eq!(a.doc, doc);
    let mut wired = api;
    wired["2"]["inputs"]["cache_iterations"] = json!(["1", 2]);
    let g = crate::api_import::restore(&wired, &cat)?;
    assert!(!crate::controls::toggleable(
        &g["nodes"][1],
        &cat["StartLoop"],
        "cache_iterations",
        &json!(false)
    ));
    Ok(())
}

//! 用真实的指针按下、移出参数行、松开和 Esc 检查事务边界。
//! 真实工作流只在内存中调整并撤销，日志不包含路径、字段名和原值。
use super::tests::{gesture, tick};
use super::*;
use crate::canvas::numbers::{Rule, rules};
use egui::{Context, Event as Input, Modifiers, PointerButton, pos2};

fn setup() -> Result<(Context, App)> {
    let ctx = Context::default();
    let mut app = App::new(parse(crate::SAMPLE)?, None, String::new());
    app.edit()["nodes"][0]["flags"]["pinned"] = json!(true);
    for _ in 0..3 {
        tick(&ctx, &mut app, vec![]);
    }
    Ok((ctx, app))
}

fn point(a: &App, x: f32, y: f32) -> Pos2 {
    pos2(x, y) * a.canvas.zoom + a.canvas.offset
}

#[test]
fn numeric_pointer_arrows_drag_and_popup() -> Result<()> {
    let (ctx, mut a) = setup()?;
    let doc = a.doc.clone();
    let left = point(&a, 24., 37.);
    gesture(&ctx, &mut a, left, left);
    let mut expected = doc.clone();
    expected["nodes"][0]["widgets_values"][0] = json!(767);
    assert_eq!(a.doc, expected);
    let right = point(&a, 206., 37.);
    gesture(&ctx, &mut a, right, right);
    assert!(a.doc == doc && a.widget.is_none());
    let start = point(&a, 110., 37.);
    gesture(&ctx, &mut a, start, start + vec2(31., 65.));
    expected["nodes"][0]["widgets_values"][0] = json!(799);
    assert_eq!(a.doc, expected);
    assert_eq!(a.undo.len(), 3);
    a.history(false);
    assert!(a.doc == doc);
    // 已经处于最小批次数，减一不能污染重做栈。
    let limit = point(&a, 24., 81.);
    gesture(&ctx, &mut a, limit, limit);
    assert!(a.doc == doc && a.redo.len() == 1);
    gesture(&ctx, &mut a, start, start);
    assert_eq!(a.widget.map(|w| (w.0, w.1)), Some((0, 0)));
    Ok(())
}

#[test]
fn numeric_drag_preview_cancel_and_commit() -> Result<()> {
    let (ctx, mut a) = setup()?;
    let doc = a.doc.clone();
    let start = point(&a, 110., 471.);
    let button = |pos, pressed| Input::PointerButton {
        pos,
        button: PointerButton::Primary,
        pressed,
        modifiers: Modifiers::NONE,
    };
    for cancel in [true, false] {
        tick(
            &ctx,
            &mut a,
            vec![Input::PointerMoved(start), button(start, true)],
        );
        let end = start - vec2(17., 0.);
        for dx in [12., 25., 17.] {
            tick(
                &ctx,
                &mut a,
                vec![Input::PointerMoved(start - vec2(dx, 0.))],
            );
            assert!(a.doc == doc && a.undo.is_empty());
        }
        if cancel {
            tick(
                &ctx,
                &mut a,
                vec![Input::Key {
                    key: Key::Escape,
                    physical_key: None,
                    pressed: true,
                    repeat: false,
                    modifiers: Modifiers::NONE,
                }],
            );
        }
        tick(&ctx, &mut a, vec![button(end, false)]);
        if cancel {
            assert!(a.doc == doc && a.undo.is_empty());
        } else {
            assert_eq!(a.doc["nodes"][2]["widgets_values"][0], json!(0.83));
            assert_eq!(a.undo.len(), 1);
            a.history(false);
            assert!(a.doc == doc);
        }
    }
    Ok(())
}

#[test]
fn numeric_step_limits_and_exact_seed() {
    let int = json!(["INT",{"min":-3,"max":97,"step":4}]);
    assert_eq!(
        Rule::read(&json!(5), &int).unwrap().adjust(-100),
        Some(json!(-3))
    );
    assert_eq!(
        Rule::read(&json!(5), &int).unwrap().adjust(1),
        Some(json!(9))
    );
    let seed = json!(["INT",{"min":0,"max":u64::MAX}]);
    let almost = json!(u64::MAX - 1);
    assert_eq!(
        Rule::read(&almost, &seed).unwrap().adjust(1),
        Some(json!(u64::MAX))
    );
    assert_eq!(
        Rule::read(&json!(u64::MAX), &seed).unwrap().adjust(-1),
        Some(almost)
    );
    assert_eq!(Rule::read(&json!(u64::MAX), &seed).unwrap().adjust(1), None);
    for bad in [
        json!(["COMBO", {}]),
        json!(["INT",{"step":0}]),
        json!(["FLOAT",{"min":9,"max":5}]),
        json!(["INT",{"display":"color"}]),
        json!(["INT",{"read_only":true}]),
        json!(["FLOAT",{"step":-1}]),
    ] {
        assert!(Rule::read(&json!(1), &bad).is_none());
    }
}

fn get_rule(a: &App, i: usize, j: usize) -> Result<Rule> {
    let n = &a.g()["nodes"][i];
    let meta = crate::controls::editor_meta(n, &a.catalog);
    rules(
        n,
        meta,
        subgraphs(&a.doc),
        &a.catalog,
        &prompt::names(n, meta),
    )
    .into_iter()
    .find(|(slot, _)| *slot == j)
    .map(|(_, r)| r)
    .context("没有可调参数")
}

#[test]
fn numeric_new_source_named_dictionary_and_subgraph() -> Result<()> {
    let (_, mut a) = setup()?;
    let width = get_rule(&a, 0, 0)?;
    a.edit()["nodes"][0]["inputs"][0]["link"] = json!(31);
    assert!(a.action(Action::Adjust(0, 0, width, 1)).is_err());
    assert!(a.undo.is_empty() && get_rule(&a, 0, 0).is_err());
    a.edit()["nodes"][0]["inputs"][0]["link"] = V::Null;
    a.edit()["nodes"][0]["widgets_values"][0] = json!(120);
    assert!(a.action(Action::Adjust(0, 0, width, 1)).is_err());
    assert!(a.undo.is_empty());
    let kv = json!({"gain":0.2,"metadata":"unchanged"});
    let d =
        json!({"nodes":[{"type":"Custom","id":1,"widgets_values":kv,"widgets_values_named":kv}]});
    let mut a = App::new(d.clone(), None, String::new());
    a.catalog =
        json!({"Custom":{"input":{"required":{"gain":["FLOAT",{"step":0.05,"min":0,"max":1}]}}}});
    a.action(Action::Adjust(0, 0, get_rule(&a, 0, 0)?, 2))?;
    for k in ["widgets_values", "widgets_values_named"] {
        assert_eq!(
            a.doc["nodes"][0][k],
            json!({"gain":0.3,"metadata":"unchanged"})
        );
    }
    a.history(false);
    assert_eq!(a.doc, d);
    let d = parse(include_str!("../../examples/bindings.json"))?;
    let i = list(&d["nodes"]).len() - 1;
    let mut a = App::new(d.clone(), None, String::new());
    a.catalog = json!({"ImageScaleBy":{"input":{"required":{"scale_by":["FLOAT",{"step":0.01,"min":0.01,"max":8}]}}}});
    a.action(Action::Adjust(i, 1, get_rule(&a, i, 1)?, 8))?;
    assert_eq!(a.doc["nodes"][i]["widgets_values"][1], json!(0.58));
    assert!(a.doc["definitions"] == d["definitions"]);
    a.history(false);
    assert!(a.doc == d);
    Ok(())
}

/// 只使用 /object_info 声明，不执行或保存任何外部工作流。
#[test]
fn numeric_local_graphs() -> Result<()> {
    let Some(dir) = std::env::var_os("BETTER_CUI_TEXT_WORKFLOWS") else {
        return Ok(());
    };
    let cat = if let Ok(base) = std::env::var("BETTER_CUI_TEST_SERVER") {
        backend::catalog(&base)?
    } else {
        V::Null
    };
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
                let rs = rules(n, meta, subgraphs(&doc), &a.catalog, &fields);
                for (j, key) in fields.iter().enumerate() {
                    if list(&n["inputs"])
                        .iter()
                        .any(|p| !p["link"].is_null() && p["widget"]["name"] == *key)
                    {
                        assert!(!rs.iter().any(|(k, _)| *k == j));
                        protected += 1;
                    }
                }
                for (j, rule) in rs {
                    count += 1;
                    let delta = if rule.adjust(1).is_some() { 1 } else { -1 };
                    if rule.adjust(delta).is_none() {
                        continue;
                    }
                    a.action(Action::Adjust(idx, j, rule, delta))?;
                    assert!(a.doc != doc);
                    a.history(false);
                    assert!(a.doc == doc && a.sub == sub && a.undo.is_empty());
                    changed += 1;
                }
            }
        }
    }
    println!(
        "number_local graphs={graphs} adjustable={count} edited_undone={changed} linked_excluded={protected} submitted=0"
    );
    Ok(())
}

#[test]
fn numeric_browser_bridge() -> Result<()> {
    let Some(dir) = std::env::var_os("BETTER_CUI_NUMBER_CASES") else {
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
        let rule = get_rule(&a, i, j)?;
        a.action(Action::Adjust(
            i,
            j,
            rule,
            c["steps"].as_i64().unwrap() as i32,
        ))?;
        results.push(json!({"doc":a.doc,"api":prompt::export_graph(&a.doc,&a.catalog)?}));
        a.history(false);
        assert!(a.doc == doc);
    }
    write_new_json(&dir.join("result.json"), &V::Array(results))?;
    Ok(())
}

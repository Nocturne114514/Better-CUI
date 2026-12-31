//! 通过真实指针、工作流副本及隔离后端核对修改范围。测试名称中的
//! compat_upstream_fixture 让全量脚本只在安装了合成权重的服务运行该用例。
use super::*;
use crate::app::tests::{drain_requests, gesture, text_control, tick};
use egui::Context;

fn example() -> Result<App> {
    let doc = parse(include_str!("../../examples/model-paths.json"))?;
    verify_links(&doc)?;
    let mut app = App::new(doc, None, String::new());
    app.catalog = serde_json::from_str(include_str!(
        "../../scripts/compat/model-paths-catalog.json"
    ))?;
    Ok(app)
}

fn click(ctx: &Context, app: &mut App, label: &str) {
    for _ in 0..3 {
        tick(ctx, app, vec![]);
    }
    let p = text_control(ctx, app, label, 0.);
    gesture(ctx, app, p, p);
}

#[test]
fn model_paths_click_apply_and_undo() -> Result<()> {
    let mut app = example()?;
    let ctx = Context::default();
    let before = app.doc.clone();
    click(&ctx, &mut app, "文件");
    click(&ctx, &mut app, "检查模型路径");
    let d = app.path_check.as_ref().context("未打开模型路径检查")?;
    let report = &d.report;
    assert!(d.selected().is_empty());
    assert_eq!(
        report.rows.iter().map(|r| r.state).collect::<Vec<_>>(),
        [
            State::Moved,
            State::Separator,
            State::Ambiguous,
            State::Missing,
            State::Empty,
            State::Moved
        ]
    );
    assert_eq!(report.rows[5].mode, 4);
    assert!(report.rows[2].suggested.is_none());
    click(&ctx, &mut app, "勾选分隔符差异");
    assert!(app.doc == before && app.undo.is_empty());
    click(&ctx, &mut app, "应用 1 项");
    let mut expected = before.clone();
    let n = &mut expected["nodes"][1];
    n["widgets_values"][0] = json!("Paper\\Ink.safetensors");
    n["widgets_values_named"]["lora_name"] = n["widgets_values"][0].clone();
    assert!(app.doc == expected && app.undo.len() == 1, "{}", app.status);
    app.history(false);
    assert!(app.doc == before);
    app.history(true);
    assert!(app.doc == expected);
    app.check_model_paths(false)?;
    click(&ctx, &mut app, "定位");
    assert_eq!(app.canvas.selected, [0]);
    assert!(app.path_check.is_none() && app.doc == expected && app.inspector);
    Ok(())
}

#[test]
fn model_paths_choose_ambiguous_cancel_and_commit() -> Result<()> {
    let mut app = example()?;
    let ctx = Context::default();
    // 保留重名的一行，确认选择写入的是完整相对路径，不能只存文件名。
    let n = app.doc["nodes"][2].clone();
    app.doc = empty_workflow();
    app.doc["nodes"] = json!([n]);
    app.doc["nodes"][0]["inputs"][0]["link"] = V::Null;
    app.doc["nodes"][0]["outputs"][0]["links"] = json!([]);
    let before = app.doc.clone();
    for commit in [false, true] {
        app.check_model_paths(false)?;
        click(&ctx, &mut app, "选择…");
        click(&ctx, &mut app, "B\\Light.safetensors");
        assert!(app.doc == before && app.undo.is_empty());
        click(&ctx, &mut app, if commit { "应用 1 项" } else { "关闭" });
        assert!(app.path_check.is_none());
        if !commit {
            assert!(app.doc == before && app.undo.is_empty());
        }
    }
    assert_eq!(
        app.doc["nodes"][0]["widgets_values"][0],
        "B\\Light.safetensors"
    );
    assert_eq!(app.doc["nodes"][0]["widgets_values"][1], 0.75);
    app.history(false);
    assert!(app.doc == before);
    Ok(())
}

#[test]
fn model_paths_multiple_fields_stale_and_rejected() -> Result<()> {
    let cat = json!({"DualCLIPLoader":{"input":{"required":{"clip_name1":[["A/a.gguf","B/b.gguf"]],"clip_name2":[["B/b.gguf","A/a.gguf"]]}}}});
    let mut doc = empty_workflow();
    doc["nodes"] = json!([{"type":"DualCLIPLoader","id":11,"inputs":[],
        "widgets_values":{"clip_name1":"old/a.gguf","clip_name2":"old/b.gguf","ext":true},
        "widgets_values_named":{"clip_name1":"old/a.gguf","clip_name2":"old/b.gguf","plugin":123}}]);
    let mut app = App::new(doc.clone(), None, String::new());
    app.catalog = cat.clone();
    app.check_model_paths(false)?;
    let mut d = app.path_check.take().unwrap();
    assert_eq!(d.report.rows.len(), 2);
    for row in &mut d.draft {
        row.checked = true;
    }
    let mut invalid = d.selected();
    invalid[1].1 = "../A/a.gguf".to_string();
    assert!(d.report.changed(&doc, &cat, &invalid).is_err());
    let mut linked = doc.clone();
    linked["nodes"][0]["inputs"] = json!([{"name":"clip_name1","link":2}]);
    assert!(d.report.changed(&linked, &cat, &d.selected()).is_err());
    let stale = Report::scan(&linked, &cat);
    assert_eq!((stale.connected, stale.rows.len()), (1, 1));
    linked["nodes"][0]["widgets_values_named"]["clip_name2"] = json!("different");
    assert_eq!(Report::scan(&linked, &cat).rows[0].state, State::Conflict);
    assert!(app.doc == doc && app.undo.is_empty());
    app.apply_paths(&d)?;
    let n = &app.doc["nodes"][0];
    assert_eq!(
        n["widgets_values"],
        json!({"clip_name1":"A/a.gguf","clip_name2":"B/b.gguf","ext":true})
    );
    assert_eq!(n["widgets_values_named"]["plugin"], 123);
    app.history(false);
    assert!(app.doc == doc);
    Ok(())
}

#[test]
fn model_paths_shared_definition_and_promoted_instance() -> Result<()> {
    let mut app = example()?;
    app.canvas.selected = vec![1];
    app.action(Action::Pack)?;
    let index = list(&app.doc["nodes"])
        .iter()
        .position(|n| subgraphs(&app.doc)[0]["id"] == n["type"])
        .unwrap();
    app.action(Action::Open(index))?;
    app.action(Action::Promote(0, 1, true))?;
    app.back();
    let mut other = app.doc["nodes"][index].clone();
    other["id"] = json!(88);
    for p in other["inputs"].as_array_mut().unwrap() {
        p["link"] = V::Null;
    }
    for p in other["outputs"].as_array_mut().unwrap() {
        p["links"] = json!([]);
    }
    app.doc["nodes"].as_array_mut().unwrap().push(other);
    verify_links(&app.doc)?;
    let doc = app.doc.clone();
    let report = Report::scan(&doc, &app.catalog);
    let hosts: Vec<_> = report
        .rows
        .iter()
        .enumerate()
        .filter(|(_, row)| row.promoted)
        .collect();
    assert_eq!(hosts.len(), 2);
    assert!(!report.rows.iter().any(|r| r.scope.is_some()));
    let (i, row) = hosts.into_iter().find(|(_, row)| row.id == 88).unwrap();
    let next = report.changed(&doc, &app.catalog, &[(i, row.suggested.clone().unwrap())])?;
    assert!(
        next["definitions"] == doc["definitions"] && next["nodes"][index] == doc["nodes"][index]
    );
    assert_eq!(
        next["nodes"][row.node]["widgets_values"][0],
        "Paper\\Ink.safetensors"
    );
    verify_links(&next)?;
    Ok(())
}

#[test]
#[ignore = "隔离服务的合成 1×1 模型"]
fn compat_upstream_fixture_model_paths() -> Result<()> {
    let base = std::env::var("BETTER_CUI_COMPAT_SERVER")?;
    ensure!(base == "http://127.0.0.1:18189", "只允许隔离服务");
    let cat = backend::catalog(&base)?;
    let mut doc = parse(include_str!("../../scripts/compat/adapters.json"))?;
    delete(&mut doc, &[1, 4, 5, 6]);
    let mut n = prompt::create(
        "LoraLoaderModelOnly",
        &cat["LoraLoaderModelOnly"],
        [420., 200.],
    );
    n["widgets_values"] = json!(["旧目录/蓝色 #2.safetensors", 1.0]);
    n["widgets_values_named"] =
        json!({"lora_name":"旧目录/蓝色 #2.safetensors","strength_model":1.0});
    let idx = insert(&mut doc, n)?;
    connect(&mut doc, (0, 0), (idx, 0))?;
    connect(&mut doc, (idx, 0), (1, 0))?;
    verify_links(&doc)?;
    let mut app = App::new(doc.clone(), None, base);
    app.catalog = cat;
    let ctx = Context::default();
    for promoted in [false, true] {
        if promoted {
            app.canvas.selected = vec![idx];
            app.action(Action::Pack)?;
            app.action(Action::Open(idx))?;
            app.action(Action::Promote(0, 1, true))?;
            app.back();
        }
        let before = app.doc.clone();
        app.check_model_paths(false)?;
        let mut d = app.path_check.take().unwrap();
        assert_eq!(d.report.rows.len(), 1);
        assert_eq!(d.report.rows[0].promoted, promoted);
        assert_eq!(d.report.rows[0].state, State::Moved);
        d.draft[0].checked = true;
        app.apply_paths(&d)?;
        assert!(app.doc["definitions"] == before["definitions"]);
        let api = prompt::compile(&app.doc, &app.catalog)?;
        let loader = api
            .as_object()
            .unwrap()
            .values()
            .find(|n| n["class_type"] == "LoraLoaderModelOnly")
            .unwrap();
        assert_eq!(loader["inputs"]["lora_name"], "Studio\\蓝色 #2.safetensors");
        if let Some(folder) = std::env::var_os("BETTER_CUI_PATH_EXPORT") {
            let name = if promoted {
                "promoted.json"
            } else {
                "direct.json"
            };
            write_new_json(&std::path::PathBuf::from(folder).join(name), &app.doc)?;
        }
        app.start(true);
        drain_requests(&ctx, &mut app);
        assert_eq!(app.gallery.text["4"], "3.0000", "{}", app.status);
        app.history(false);
        assert!(app.doc == before);
        println!("model_paths_live promoted={promoted} output=3.0000 undo=match");
    }
    Ok(())
}

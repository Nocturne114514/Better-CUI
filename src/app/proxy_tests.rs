//! 旧代理控件只在合成示例中构造。所有测试都检查实际展开后的内部参数。
use super::tests::drain_requests;
use super::*;
use crate::subgraph::proxy::{migrate, pending};
use std::fs;

const SCALE: &str = include_str!("../../examples/proxy-scale.json");
const ROUTES: &str = include_str!("../../examples/proxy-routes.json");

#[test]
fn proxy_shared_instances_and_undo() -> Result<()> {
    let mut doc = parse(SCALE)?;
    let mut other = doc["nodes"][1].clone();
    other["id"] = json!(12);
    other["inputs"][0]["link"] = V::Null;
    other["outputs"][0]["links"] = json!([]);
    other["properties"]["proxyWidgets"] = json!([["6", "6: height"], ["6", "width"]]);
    other["widgets_values"] = json!([512, 640]);
    let second = list(&doc["nodes"]).len();
    doc["nodes"].as_array_mut().unwrap().push(other);
    let mut app = App::new(doc.clone(), None, String::new());
    ensure!(!pending(&app.doc), "{}", app.status);
    let child = &subgraphs(&app.doc)[0];
    assert_eq!(list(&child["inputs"]).len(), 3);
    verify_links(child)?;
    assert_eq!(app.doc["nodes"][1]["widgets_values"], json!([448, 320]));
    assert_eq!(
        app.doc["nodes"][second]["widgets_values"],
        json!([640, 512])
    );
    assert_eq!(child["nodes"][1]["widgets_values"][2], 256);
    let before = app.doc.clone();
    app.canvas.selected = vec![1];
    app.action(Action::Unpack)?;
    let scale = list(&app.doc["nodes"])
        .iter()
        .find(|n| n["type"] == "ImageScale")
        .unwrap();
    assert_eq!(
        scale["widgets_values"],
        json!(["bilinear", 448, 320, "disabled"])
    );
    assert_eq!(subgraphs(&app.doc).len(), 1);
    verify_links(&app.doc)?;
    let expanded = app.doc.clone();
    app.history(false);
    assert_eq!(app.doc, before);
    app.history(true);
    assert_eq!(app.doc, expanded);
    assert!(pending(&doc));
    Ok(())
}

#[test]
fn proxy_routed_reopen_and_paste() -> Result<()> {
    let mut doc = parse(ROUTES)?;
    doc["nodes"][4]["widgets_values"] = json!([0, false, 17]);
    let raw = crate::clipboard::selection(&doc, None, &[4])?.to_string();
    let (copy, ids) = crate::clipboard::paste_document(&super::empty_workflow(), None, &raw, None)?;
    assert!(!pending(&copy));
    let host = &copy["nodes"][ids[0]];
    assert_eq!(
        host["widgets_values_named"],
        json!({"left":0,"resize_source":false,"x":17})
    );
    let old = migrate(&doc, &V::Null)?.into_owned();
    let reopened = parse(&old.to_string())?;
    assert_eq!(migrate(&reopened, &V::Null)?.as_ref(), &old);
    let (out, _) = crate::subgraph::unpack(&doc, None, &[4], &V::Null)?;
    assert_eq!(crate::routes::Routes::read(&out)?.points.len(), 6);
    assert_eq!(out["nodes"][4]["widgets_values"][0], 0);
    assert_eq!(out["nodes"][5]["widgets_values"], json!([17, 0, false]));
    verify_links(&out)
}

#[test]
fn proxy_malformed_is_atomic() -> Result<()> {
    for entry in [
        json!(["404", "height"]),
        json!(["6", "width"]),
        json!(["6", "foo"]),
        json!(null),
    ] {
        let mut doc = parse(SCALE)?;
        doc["nodes"][1]["properties"]["proxyWidgets"][1] = entry;
        let mut app = App::new(doc.clone(), None, String::new());
        assert!(app.convert_proxies().is_err());
        assert!(app.undo.is_empty() && app.doc == doc);
        assert!(crate::subgraph::unpack(&doc, None, &[1], &V::Null).is_err());
    }
    Ok(())
}

/// 离线没有插件输入声明时，重试必须沿用用户打开的文档，不能重读磁盘。
#[test]
fn proxy_catalog_retry() -> Result<()> {
    let mut doc = parse(SCALE)?;
    let inner = &mut graph_mut(&mut doc, Some(0))["nodes"][1];
    inner["type"] = json!("SyntheticScale");
    inner["inputs"].as_array_mut().unwrap().truncate(3);
    let mut app = App::new(doc.clone(), None, String::new());
    assert_eq!(app.doc, doc);
    app.catalog = json!({"SyntheticScale":{"input":{"required":{
       "image":["IMAGE"],"upscale_method":["COMBO"],"width":["INT"],"height":["INT"],"crop":["COMBO"]
    }}}});
    app.convert_proxies()?;
    assert!(!pending(&app.doc));
    let (flat, _) = crate::subgraph::unpack(&app.doc, None, &[1], &app.catalog)?;
    let node = list(&flat["nodes"])
        .iter()
        .find(|n| n["type"] == "SyntheticScale")
        .unwrap();
    assert_eq!(node["widgets_values"][2], 320);
    app.history(false);
    assert_eq!(app.doc, doc);
    Ok(())
}

/// 项不存在时沿用模板默认值，显式 null 必须保留，包括展开之后。
#[test]
fn proxy_missing_and_null() -> Result<()> {
    for (values, expected) in [(json!([512]), json!(256)), (json!([512, null]), V::Null)] {
        let mut doc = parse(SCALE)?;
        doc["nodes"][1]["widgets_values"] = values;
        let migrated = migrate(&doc, &V::Null)?;
        assert_eq!(
            migrated["nodes"][1]["widgets_values_named"].get("height"),
            Some(&expected)
        );
        let (flat, _) = crate::subgraph::unpack(&doc, None, &[1], &V::Null)?;
        let n = list(&flat["nodes"])
            .iter()
            .find(|n| n["type"] == "ImageScale")
            .unwrap();
        assert_eq!(n["widgets_values"][2], expected);
    }
    Ok(())
}

/// 仅供浏览器对照脚本使用。临时目录中的输入均为本仓库合成样本。
#[test]
fn proxy_browser_cases() -> Result<()> {
    let Some(dir) = std::env::var_os("BETTER_CUI_PROXY_CASES") else {
        return Ok(());
    };
    let catalog = backend::catalog("http://127.0.0.1:18189")?;
    for entry in fs::read_dir(dir)? {
        let p = entry?.path();
        if p.extension().is_none_or(|x| x != "case") {
            continue;
        }
        let raw = parse(&fs::read_to_string(&p)?)?;
        let doc = migrate(&raw, &catalog)?;
        let idx = list(&doc["nodes"])
            .iter()
            .position(|n| n["type"] == subgraphs(&doc)[0]["id"])
            .unwrap();
        let (flat, _) = crate::subgraph::unpack(&raw, None, &[idx], &catalog)?;
        let compiled = prompt::compile(&raw, &catalog)?;
        ensure!(
            compiled == prompt::compile(&doc, &catalog)?,
            "迁移前后执行图不同"
        );
        let targets = list(&raw["nodes"])
            .iter()
            .filter(|n| n["type"] == "PreviewImage")
            .map(|n| key(&n["id"]))
            .collect::<Vec<_>>();
        ensure!(
            compiled == prompt::compile_outputs(&raw, &catalog, &targets)?,
            "分支编译不同"
        );
        for (ext, item) in [("migrated", doc.as_ref()), ("unpacked", &flat)] {
            verify_links(item)?;
            fs::write(p.with_extension(ext), item.to_string())?;
        }
    }
    Ok(())
}

#[test]
#[ignore = "只在隔离服务对照合成工作流的输出像素"]
fn proxy_execution_pixels() -> Result<()> {
    let base = std::env::var("BETTER_CUI_TEST_SERVER")?;
    ensure!(base == "http://127.0.0.1:18189", "只允许隔离服务");
    let ctx = egui::Context::default();
    let execute = |doc: V, id: &str| -> Result<image::RgbImage> {
        let mut app = App::new(doc, None, base.clone());
        app.start(true);
        drain_requests(&ctx, &mut app);
        ensure!(app.status.starts_with("完成"), "{}", app.status);
        let p = &app.gallery.nodes[id][0].original.as_ref().unwrap().path;
        Ok(image::load_from_memory(&fs::read(p)?)?.to_rgb8())
    };
    for (input, idx, id) in [(SCALE, 1, "3"), (ROUTES, 4, "6")] {
        let raw = parse(input)?;
        let (flat, _) = crate::subgraph::unpack(&raw, None, &[idx], &V::Null)?;
        let actual = execute(raw, id)?;
        let expanded = execute(flat, id)?;
        ensure!(actual == expanded, "展开后像素变化");
        if idx == 1 {
            assert_eq!(actual.dimensions(), (448, 320));
        } else {
            // 以直接修改原始渐变示例的节点作为独立参照，排除两端都忽略代理值的情况。
            let mut direct = parse(crate::SAMPLE)?;
            direct["nodes"][3]["widgets_values"][0] = json!(116);
            direct["nodes"][4]["widgets_values"] = json!([25, 0, true]);
            ensure!(actual == execute(direct, id)?, "与直接设置的控件结果不同");
        }
        println!(
            "proxy_pixels output={id} dimensions={}x{} rgb=match",
            actual.width(),
            actual.height()
        );
    }
    Ok(())
}

/// 用合成输出节点检查列表、对象和插件序列化。数组即使与上游引用同形，
/// 也不能触发分支编译器去寻找不存在的节点。
fn structured_fixture(class: &str, field: &str, value: V) -> Result<(V, V)> {
    let mut doc = super::empty_workflow();
    let mut node = json!({"type":class,"pos":[100,120],"size":[320,180],"flags":{},"mode":0,
        "inputs":[{"name":field,"type":"LORAS","widget":{"name":field},"link":null}],
        "outputs":[],"widgets_values":[value],"widgets_values_named":{(field):value}});
    if class == extensions::TRIGGER {
        node["properties"] = json!({"__lm_widget_ids":[field]});
    }
    insert(&mut doc, node)?;
    let (doc, _) = crate::subgraph::pack(&doc, None, &[0], &Default::default())?;
    let cat = json!({(class):{"input":{"required":{(field):["LORAS"]}},"output_node":true}});
    Ok((doc, cat))
}

#[test]
fn proxy_structured_promote_migrate_reopen_and_unpack() -> Result<()> {
    for (class, field, val, expected) in [
        (
            "SyntheticList",
            "items",
            json!(["404", 0]),
            json!({"__value__":["404",0]}),
        ),
        (
            "SyntheticCrop",
            "crop",
            json!({"crop":{"x":2,"width":120}}),
            json!({"crop":{"x":2,"width":120}}),
        ),
        (
            extensions::TRIGGER,
            "toggle_trigger_words",
            json!([{"text":"rain","strength":0.75}]),
            json!({"__value__":[{"text":"(rain:0.75)","strength":0.75}]}),
        ),
    ] {
        let (original, cat) = structured_fixture(class, field, val.clone())?;
        let mut legacy = original.clone();
        let target = key(&subgraphs(&legacy)[0]["nodes"][0]["id"]);
        legacy["nodes"][0]["properties"]["proxyWidgets"] = json!([[target, field]]);
        legacy["nodes"][0]["widgets_values"] = json!([val]);
        let promoted = crate::subgraph::promote(&original, 0, 0, 0, true, &cat)?;
        for doc in [promoted, migrate(&legacy, &cat)?.into_owned()] {
            let reopened = parse(&doc.to_string())?;
            assert_eq!(reopened["nodes"][0]["widgets_values_named"][field], val);
            let full = prompt::compile(&reopened, &cat)?;
            let id = full.as_object().unwrap().keys().next().unwrap();
            assert_eq!(full[id]["inputs"][field], expected);
            assert_eq!(
                prompt::compile_outputs(&reopened, &cat, std::slice::from_ref(id))?,
                full
            );
            let (flat, _) = crate::subgraph::unpack(&reopened, None, &[0], &cat)?;
            verify_links(&flat)?;
            assert_eq!(flat["nodes"][0]["widgets_values"][0], val);
            let api = prompt::compile(&flat, &cat)?;
            assert_eq!(
                api.as_object().unwrap().values().next().unwrap()["inputs"][field],
                expected
            );
        }
        legacy["nodes"][0]["widgets_values"][0] = json!({"__value__":[]});
        assert!(migrate(&legacy, &cat).is_err());
        assert!(pending(&legacy));
    }
    Ok(())
}

#[test]
fn proxy_structured_shared_lora_is_independent() -> Result<()> {
    let doc = parse(include_str!("../../examples/lora-stack.json"))?;
    let (mut packed, ids) = crate::subgraph::pack(&doc, None, &[7], &Default::default())?;
    let idx = ids[0];
    let mut second = packed["nodes"][idx].clone();
    second["outputs"][0]["links"] = json!([]);
    let copy = insert(&mut packed, second)?;
    let promoted = crate::subgraph::promote(&packed, 0, 0, 1, true, &V::Null)?;
    assert_eq!(
        promoted["nodes"][idx]["widgets_values"][0],
        doc["nodes"][7]["widgets_values"][2]
    );
    let mut app = App::new(promoted.clone(), None, String::new());
    let mut host = app.doc["nodes"][idx].clone();
    host["widgets_values"][0][0]["strength"] = json!(0.125);
    app.apply_widgets(idx, host, &["loras".into()])?;
    assert_eq!(app.doc["nodes"][copy], promoted["nodes"][copy]);
    assert_eq!(
        app.doc["nodes"][idx]["widgets_values_named"]["loras"][0]["strength"],
        0.125
    );
    let (flat, _) = crate::subgraph::unpack(&app.doc, None, &[idx], &V::Null)?;
    assert!(list(&flat["nodes"]).iter().any(
        |n| n["type"] == extensions::STACKER && n["widgets_values"][2][0]["strength"] == 0.125
    ));
    app.history(false);
    assert_eq!(app.doc, promoted);
    Ok(())
}

#[test]
fn proxy_structured_editor_click_invalid_apply_cancel_and_undo() -> Result<()> {
    use super::tests::{gesture, text_control, tick};
    let (doc, cat) = structured_fixture("SyntheticCrop", "crop", json!({"width":96}))?;
    let initial = crate::subgraph::promote(&doc, 0, 0, 0, true, &cat)?;
    let ctx = egui::Context::default();
    let mut a = App::new(initial.clone(), None, String::new());
    a.event(&ctx, Event::Catalog(cat));
    a.inspect_node(&key(&a.doc["nodes"][0]["id"]))?;
    let click = |app: &mut App, text: &str| {
        for _ in 0..3 {
            tick(&ctx, app, vec![]);
        }
        let pos = text_control(&ctx, app, text, 1050.);
        gesture(&ctx, app, pos, pos);
    };
    let replace = |app: &mut App, raw: &str| {
        let key = |pressed| egui::Event::Key {
            key: Key::A,
            physical_key: None,
            pressed,
            repeat: false,
            modifiers: egui::Modifiers::COMMAND,
        };
        tick(
            &ctx,
            app,
            vec![key(true), key(false), egui::Event::Paste(raw.to_string())],
        );
    };
    click(&mut a, "编辑 JSON");
    click(&mut a, "width");
    replace(&mut a, "{");
    click(&mut a, "应用 JSON");
    text_control(&ctx, &mut a, "JSON 格式有误", 1050.);
    assert_eq!(a.doc, initial);
    click(&mut a, "放弃编辑");
    assert!(a.undo.is_empty());
    click(&mut a, "编辑 JSON");
    click(&mut a, "width");
    replace(&mut a, r#"{"width":128}"#);
    click(&mut a, "应用 JSON");
    assert_eq!(
        a.doc["nodes"][0]["widgets_values_named"]["crop"]["width"],
        128
    );
    assert_eq!(a.doc["nodes"][0]["widgets_values"][0]["width"], 128);
    assert_eq!(a.undo.len(), 1);
    a.history(false);
    assert_eq!(a.doc, initial);
    Ok(())
}

#[test]
fn proxy_fixed_primitive_multi_host_and_auxiliary_slots() -> Result<()> {
    let mut doc = parse(SCALE)?;
    let inner = graph_mut(&mut doc, Some(0));
    let primitive = json!({"type":"PrimitiveNode","pos":[0,0],"size":[200,90],"title":"共享高度",
        "inputs":[],"outputs":[{"name":"INT","type":"INT","widget":{"name":"height"},"links":[]}],
        "widgets_values":[768,"fixed"],"properties":{}});
    let i = insert(inner, primitive)?;
    connect(inner, (i, 0), (1, 3))?;
    let id = key(&inner["nodes"][i]["id"]);
    let edge = inner["nodes"][1]["inputs"][3]["link"].clone();
    let host = &mut doc["nodes"][1];
    host["properties"]["proxyWidgets"] = json!([
        ["-1", "width"],
        ["6", "$$canvas-image-preview"],
        ["6", "control_after_generate"],
        [id, "value"]
    ]);
    host["widgets_values"] = json!([448, null, null, 320]);
    let mut other = host.clone();
    other["inputs"][0]["link"] = V::Null;
    other["outputs"][0]["links"] = json!([]);
    other["widgets_values"][3] = json!(640);
    other["properties"]["proxyWidgets"][3][1] = json!("height");
    let second = insert(&mut doc, other)?;
    let converted = migrate(&doc, &V::Null)?;
    let g = graph(&converted, Some(0));
    verify_links(g)?;
    assert_eq!(g["inputs"][2]["linkIds"], json!([edge]));
    assert_eq!(
        g["nodes"][i]["properties"]["proxyBypassedToSubgraphInput"],
        "共享高度"
    );
    assert_eq!(g["nodes"][1]["widgets_values"][2], 768);
    for (i, h) in [(1, 320), (second, 640)] {
        assert_eq!(converted["nodes"][i]["widgets_values"], json!([448, h]));
        assert_eq!(converted["nodes"][i]["widgets_values_named"]["共享高度"], h);
        let (flat, _) = crate::subgraph::unpack(&converted, None, &[i], &V::Null)?;
        verify_links(&flat)?;
        assert!(
            list(&flat["nodes"])
                .iter()
                .any(|n| n["type"] == "ImageScale" && n["widgets_values"][2] == h)
        );
    }
    let mut bad = doc.clone();
    graph_mut(&mut bad, Some(0))["nodes"][i]["widgets_values"][1] = json!("increment");
    assert!(migrate(&bad, &V::Null).is_err());
    bad = doc.clone();
    bad["nodes"][1]["widgets_values"][2] = json!("fixed");
    assert!(migrate(&bad, &V::Null).is_err());
    assert!(pending(&doc));
    Ok(())
}

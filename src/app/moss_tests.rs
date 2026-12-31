//! 离线样本和上游隔离服务测试。实际文件只在内存中编译且不输出任何参数。
use super::*;
use crate::moss::{self, CLASS, View};

#[test]
fn moss_custom_weights_history() -> Result<()> {
    let doc = parse(include_str!("../../examples/moss.json"))?;
    let mut a = App::new(doc.clone(), None, String::new());
    let mut n = a.doc["nodes"][0].clone();
    let fields = prompt::names(&n, &moss::META);
    let original = View::read(&n, &moss::META).unwrap();
    assert!(original.hidden(&n, "m_L00"));
    assert_eq!(original.weights[48], 0.20);
    n["widgets_values"][0] = json!("Custom");
    n["widgets_values"][1] = json!(1.25);
    n["widgets_values"][9] = json!(0.1);
    n["widgets_values"][50] = json!(0.97);
    a.apply_widgets(0, n, &fields)?;
    let mut n = a.doc["nodes"][0].clone();
    let view = View::read(&n, &moss::META).unwrap();
    assert!(!view.hidden(&n, "m_L00"));
    assert!(view.info.contains("L00=0.13") && view.info.contains("L41=1.00"));
    assert!(pair(&n["size"])[1] > 1200.);
    let custom = a.doc.clone();
    n["widgets_values"][0] = json!("Base-preserve");
    a.apply_widgets(0, n, &fields)?;
    assert_eq!(a.doc["nodes"][0]["widgets_values"][50], json!(0.97));
    a.history(false);
    assert_eq!(a.doc, custom);
    a.history(false);
    assert_eq!(a.doc, doc);
    Ok(())
}

#[test]
fn moss_autogrow_slots_and_required_inputs() -> Result<()> {
    let mut a = App::new(parse(crate::COMPARE)?, None, String::new());
    let meta = crate::controls::editor_meta(&a.doc["nodes"][6], &V::Null);
    let mut m = json!({"EmptyImage":{},"FeatherMask":{},"SolidMask":{},"ImageCompositeMasked":{},"ImageCompare":{"output_node":true,"input":{"required":{"compare_view":["IMAGECOMPARE",{}]}}}});
    m["BatchImagesNode"] = meta.clone();
    assert_eq!(
        list(&prompt::create("BatchImagesNode", meta, [0., 0.])["inputs"]).len(),
        2
    );
    let old = a.doc.clone();
    a.action(Action::Connect((Some(0), 0), (Some(6), 2)))?;
    assert_eq!(a.doc["nodes"][6]["inputs"][3]["name"], "images.image3");
    a.action(Action::Detach(json!(6)))?;
    verify_links(a.g())?;
    let api = prompt::compile(&a.doc, &m)?;
    assert_eq!(
        api["7"]["inputs"],
        json!({"images.image0":["2",0],"images.image1":["1",0]})
    );
    assert_eq!(
        api["6"]["inputs"]["compare_view"],
        json!({"__value__":["",""]})
    );
    a.history(false);
    a.history(false);
    assert_eq!(a.doc, old);
    a.action(Action::Detach(json!(6)))?;
    a.action(Action::Detach(json!(7)))?;
    assert!(
        prompt::compile(&a.doc, &m)
            .unwrap_err()
            .to_string()
            .contains("images.image0")
    );
    Ok(())
}

/// 后续 VAE 与参数插槽随参考图一起移动，悬空线头仍绑定原槽。
#[test]
fn moss_autogrow_migrates_following_wires() -> Result<()> {
    let mut a = App::new(parse(crate::COMPARE)?, None, String::new());
    let meta = crate::controls::editor_meta(
        &json!({"type":"TextEncodeMOSSImageEdit","widgets_values":["","",1]}),
        &V::Null,
    );
    let n = prompt::create("TextEncodeMOSSImageEdit", meta, [0., 0.]);
    assert_eq!(n["inputs"][3]["name"], "vae");
    let idx = insert(&mut a.doc, n)?;
    let src = insert(
        &mut a.doc,
        json!({"type":"V","outputs":[{"type":"VAE","links":[]}],"inputs":[],"pos":[0,0]}),
    )?;
    a.action(Action::Connect((Some(src), 0), (Some(idx), 3)))?;
    a.action(Action::Park(
        crate::relink::LinkStart::Input((Some(idx), 4)),
        egui::pos2(19., 23.),
    ))?;
    a.action(Action::Connect((Some(0), 0), (Some(idx), 1)))?;
    a.action(Action::Connect((Some(1), 0), (Some(idx), 2)))?;
    verify_links(&a.doc)?;
    assert_eq!(a.doc["nodes"][idx]["inputs"][4]["name"], "vae");
    assert_eq!(a.doc["floatingLinks"][0]["target_slot"], 5);
    let id = a.doc["nodes"][idx]["inputs"][1]["link"].clone();
    a.action(Action::Detach(id))?;
    assert_eq!(a.doc["nodes"][idx]["inputs"][3]["name"], "vae");
    assert_eq!(a.doc["floatingLinks"][0]["target_slot"], 4);
    crate::routes::Routes::read(&a.doc)?;
    verify_links(&a.doc)
}

#[test]
fn moss_named_template_and_limit() -> Result<()> {
    let m = json!({"input":{"required":{"values":["COMFY_AUTOGROW_V3",{"template":{"input":{"required":{"value":["*",{}]}},"names":["a","b"],"min":0}}],"f_string":["STRING",{}]}}});
    let mut a = App::new(parse(crate::COMPARE)?, None, String::new());
    a.catalog = json!({"StringFormat":m});
    let idx = insert(&mut a.doc, prompt::create("StringFormat", &m, [0., 0.]))?;
    assert_eq!(a.doc["nodes"][idx]["inputs"][0]["name"], "values.a");
    a.action(Action::Connect((Some(0), 0), (Some(idx), 0)))?;
    a.action(Action::Connect((Some(1), 0), (Some(idx), 1)))?;
    let inputs = &a.doc["nodes"][idx]["inputs"];
    assert_eq!(inputs[1]["name"], "values.b");
    assert_eq!(inputs[2]["name"], "f_string");
    verify_links(&a.doc)
}

#[test]
#[ignore = "需要隔离的原版 MOSS 服务和记录器"]
fn moss_upstream_merge_and_compare() -> Result<()> {
    let base = std::env::var("BETTER_CUI_TEST_SERVER")?;
    ensure!(base == "http://127.0.0.1:18189", "需要隔离服务");
    let m = backend::catalog(&base)?;
    let mut g = parse(include_str!("../../examples/moss.json"))?;
    for (i, t) in [
        "BCUI_MockMergeModel",
        "BCUI_MockMergeModel",
        "BCUI_ReadMergeWeights",
    ]
    .iter()
    .enumerate()
    {
        let mut n = prompt::create(t, &m[*t], [600., i as f32 * 160.]);
        n["title"] = json!(t);
        insert(&mut g, n)?;
    }
    connect(&mut g, (1, 0), (0, 0))?;
    connect(&mut g, (2, 0), (0, 1))?;
    connect(&mut g, (0, 0), (3, 0))?;
    for (i, preset) in ["Base-preserve", "Balanced", "SFT-detail", "Custom"]
        .iter()
        .enumerate()
    {
        let n = &mut g["nodes"][0];
        n["widgets_values"][0] = json!(preset);
        n["widgets_values"][1] = json!([0.0, 0.75, 1.25, 1.25][i]);
        if i == 3 {
            for j in 0..51 {
                n["widgets_values"][j + 3] = json!(((j * 17 + 8) % 101) as f64 / 100.);
            }
            n["widgets_values"][9] = json!(0.1);
        }
        moss::refresh(n, &m[CLASS], true);
        let view = View::read(n, &m[CLASS]).context("目录不符")?;
        save(&g, &PathBuf::from(format!("target/moss-api-{i}.json")))?;
        let api = prompt::compile(&g, &m)?;
        let mut result = None;
        backend::execute(&base, &g, &api, |event| {
            if let Event::Text(_, s) = event {
                result = Some(s);
            }
        })?;
        let weights: Vec<f64> = serde_json::from_str(&result.context("缺少权重记录")?)?;
        assert_eq!(weights.len(), 51);
        assert!(
            weights
                .iter()
                .zip(view.weights)
                .all(|(actual, shown)| (actual - shown).abs() < 1e-10)
        );
        println!("moss_preset={preset} weights=51 matched");
    }
    for skip in [None, Some(5), Some(8)] {
        let mut app = App::new(parse(crate::COMPARE)?, None, base.clone());
        if let Some(id) = skip {
            app.action(Action::Detach(json!(id)))?;
        }
        let api = prompt::compile(&app.doc, &m)?;
        let mut output = None;
        backend::execute(&base, &app.doc, &api, |ev| {
            if let Event::CompareReady(_, a, b) = ev {
                output = Some((a, b));
            }
        })?;
        assert_eq!(
            output,
            Some((
                usize::from(skip != Some(5)),
                2 * usize::from(skip != Some(8))
            ))
        );
    }
    println!("compare_batches=1+2,0+2,1+0 matched");
    if let Some(folder) = std::env::var_os("BETTER_CUI_TEXT_WORKFLOWS") {
        for entry in std::fs::read_dir(folder)? {
            let path = entry?.path();
            if !path
                .extension()
                .is_some_and(|s| s.eq_ignore_ascii_case("json"))
            {
                continue;
            }
            let doc = load(&path)?;
            let Some(node) = list(&doc["nodes"]).iter().find(|n| n["type"] == CLASS) else {
                continue;
            };
            let api = prompt::compile(&doc, &m)?;
            let summary = &api[key(&node["id"])]["inputs"]["merge_info"];
            assert!(summary == &node["widgets_values"][2]);
            println!(
                "moss_local compiled={} summary=match submitted=0",
                api.as_object().unwrap().len()
            );
        }
    }
    Ok(())
}

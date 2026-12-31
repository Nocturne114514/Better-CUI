//! 只导出内置合成图。真实工作流只做内存比对，不送到服务器或浏览器。
use super::*;
use crate::migrate::{apply, candidates};

fn sample() -> Result<(V, V, V)> {
    let doc = parse(include_str!("../../examples/upgrades.json"))?;
    let catalog = json!({"Scale":{"input":{"required":{"length":["INT",{"default":24}],"image":["IMAGE",{}],"method":["STRING",{}]}},"output":["MASK","IMAGE"]}});
    let rules = json!({"ResizeImagesByLongerEdge":[{"old_node_id":"ResizeImagesByLongerEdge","new_node_id":"Scale","old_widget_ids":["longer_edge"],"input_mapping":[
        {"old_id":"images","new_id":"image"},{"old_id":"longer_edge","new_id":"length"},{"new_id":"method","set_value":"area"}],
        "output_mapping":[{"old_idx":0,"new_idx":1}]}]});
    Ok((doc, catalog, rules))
}

#[test]
fn upgrades_bidirectional_slots_and_history() -> Result<()> {
    let (mut doc, catalog, rules) = sample()?;
    doc["nodes"][1]["title"] = json!("我的缩放");
    doc["nodes"][1]["widgets_values_named"] = json!({"longer_edge":111,"opaque":"ok"});
    let rows = candidates(&doc, &catalog, &rules);
    assert_eq!(rows.len(), 1);
    let mut app = App::new(doc.clone(), None, String::new());
    app.catalog = catalog;
    app.migrate_nodes(&rows, false)?;
    let upgraded = app.doc.clone();
    let n = &upgraded["nodes"][1];
    assert_eq!(n["title"], "我的缩放");
    assert_eq!(n["widgets_values"], json!([256, "area"]));
    assert_eq!(
        n["widgets_values_named"],
        json!({"length":256,"method":"area","opaque":"ok"})
    );
    assert_eq!(upgraded["links"][0][4], 1);
    assert_eq!(upgraded["links"][1][2], 1);
    verify_links(&upgraded)?;
    app.history(false);
    assert_eq!(app.doc, doc);
    app.history(true);
    assert_eq!(app.doc, upgraded);
    Ok(())
}

#[test]
fn upgrades_preserves_v1_and_floating() -> Result<()> {
    let (mut doc, catalog, rules) = sample()?;
    for l in doc["links"].as_array_mut().unwrap() {
        *l = json!({"id":l[0],"origin_id":l[1],"origin_slot":l[2],"target_id":l[3],"target_slot":l[4],"type":l[5],"hidden":true});
    }
    doc["version"] = json!(1);
    doc["floatingLinks"] = json!([{"id":8,"origin_id":2,"origin_slot":0,"target_id":-1,"target_slot":-1,"type":"IMAGE","parentId":10}]);
    doc["reroutes"] =
        json!([{"id":10,"pos":[300,300],"linkIds":[],"floating":{"slotType":"output"}}]);
    let next = apply(&doc, &catalog, &candidates(&doc, &catalog, &rules), false)?;
    assert_eq!(next["floatingLinks"][0]["origin_slot"], 1);
    assert_eq!(next["links"][1]["origin_slot"], 1);
    assert_eq!(next["links"][0]["target_slot"], 1);
    assert_eq!(next["links"][0]["hidden"], true);
    Ok(())
}

#[test]
fn upgrades_atomic_conflicts_and_bad_rules() -> Result<()> {
    let (doc, catalog, mut rules) = sample()?;
    assert!(candidates(&doc, &V::Null, &rules).is_empty());
    let plan = rules["ResizeImagesByLongerEdge"][0].clone();
    rules["ResizeImagesByLongerEdge"]
        .as_array_mut()
        .unwrap()
        .push(plan);
    let mut app = App::new(doc.clone(), None, String::new());
    app.catalog = catalog.clone();
    assert!(
        app.migrate_nodes(&candidates(&doc, &catalog, &rules), false)
            .is_err()
    );
    assert!(app.undo.is_empty());
    assert_eq!(app.doc, doc);
    let mut ambiguous = rules.clone();
    ambiguous["ResizeImagesByLongerEdge"][0]["output_mapping"] = json!([
        {"old_idx":0,"new_idx":1},{"old_idx":0,"new_idx":0}
    ]);
    assert!(
        apply(
            &doc,
            &catalog,
            &candidates(&doc, &catalog, &ambiguous)[..1],
            false
        )
        .is_err()
    );
    for part in ["input_mapping", "output_mapping"] {
        let mut invalid = rules.clone();
        invalid["ResizeImagesByLongerEdge"][0][part] = json!([]);
        assert!(
            apply(
                &doc,
                &catalog,
                &candidates(&doc, &catalog, &invalid)[..1],
                false
            )
            .is_err()
        );
    }
    Ok(())
}

fn click_upgrade(ctx: &egui::Context, app: &mut App, label: &str) {
    use super::tests::{gesture, text_control, tick};
    for _ in 0..3 {
        tick(ctx, app, vec![])
    }
    let p = text_control(ctx, app, label, 0.);
    gesture(ctx, app, p, p);
}

#[test]
fn upgrades_group_across_definitions_and_undo() -> Result<()> {
    let (mut doc, catalog, rules) = sample()?;
    doc["nodes"][1]["properties"]["cnr_id"] = json!("fixture-a");
    let mut same = doc.clone();
    same["id"] = json!("child-a");
    same["name"] = json!("缩放 A");
    let mut other = doc.clone();
    other["id"] = json!("child-b");
    other["name"] = json!("缩放 B");
    other["nodes"][1]["properties"]["cnr_id"] = json!("fixture-b");
    doc["definitions"] = json!({"subgraphs":[same,other]});
    let ctx = egui::Context::default();
    let mut app = App::new(doc.clone(), None, String::new());
    app.event(&ctx, Event::Catalog(catalog));
    app.event(&ctx, Event::Replacements(rules.clone()));
    click_upgrade(&ctx, &mut app, "升级本组");
    assert_eq!(app.undo.len(), 1);
    for scope in [None, Some(0)] {
        let g = graph(&app.doc, scope);
        assert_eq!(g["nodes"][1]["type"], "Scale");
        verify_links(g)?;
    }
    assert_eq!(graph(&app.doc, Some(1)), graph(&doc, Some(1)));
    app.history(false);
    assert_eq!(app.doc, doc);
    // 三张图的节点 ID 完全一样。跨组勾选后交换定义数组，勾选跟着定义 ID 走。
    app.event(&ctx, Event::Replacements(rules));
    click_upgrade(&ctx, &mut app, "主图  ·  #2");
    click_upgrade(&ctx, &mut app, "缩放 B  ·  #2");
    app.doc["definitions"]["subgraphs"]
        .as_array_mut()
        .unwrap()
        .swap(0, 1);
    click_upgrade(&ctx, &mut app, "升级已选  (2)");
    assert_eq!(app.doc["nodes"][1]["type"], "Scale");
    assert_eq!(graph(&app.doc, Some(0))["nodes"][1]["type"], "Scale");
    assert_eq!(graph(&app.doc, Some(1)), graph(&doc, Some(0)));
    Ok(())
}

#[test]
fn upgrades_exclusive_plans_keep_mapping() -> Result<()> {
    let (doc, catalog, mut rules) = sample()?;
    let mut second = rules["ResizeImagesByLongerEdge"][0].clone();
    second["input_mapping"][2]["set_value"] = json!("nearest");
    rules["ResizeImagesByLongerEdge"]
        .as_array_mut()
        .unwrap()
        .push(second);
    let ctx = egui::Context::default();
    let mut app = App::new(doc, None, String::new());
    app.event(&ctx, Event::Catalog(catalog));
    app.event(&ctx, Event::Replacements(rules));
    for label in ["方案 1", "方案 2", "升级已选  (1)"] {
        click_upgrade(&ctx, &mut app, label);
    }
    assert_eq!(app.undo.len(), 1);
    assert_eq!(
        app.doc["nodes"][1]["widgets_values"],
        json!([256, "nearest"])
    );
    Ok(())
}

#[test]
fn upgrades_click_repair_and_undo() -> Result<()> {
    let (mut doc, catalog, rules) = sample()?;
    let mut sub = doc.clone();
    sub["id"] = json!("upgrade-child");
    sub["name"] = json!("缩放");
    sub["nodes"][0]["outputs"][0]["links"] = json!([]);
    doc["definitions"] = json!({"subgraphs":[sub]});
    let ctx = egui::Context::default();
    let mut app = App::new(doc.clone(), None, String::new());
    app.event(&ctx, Event::Catalog(catalog));
    app.event(&ctx, Event::Replacements(rules));
    let click = |app: &mut App, label: &str| click_upgrade(&ctx, app, label);
    // 第二张图失败时，第一张图也必须保持原样。未勾选时不能擅自修复。
    click(&mut app, "全部升级");
    assert_eq!(app.doc, doc);
    assert!(
        app.undo.is_empty()
            && app
                .upgrade_rules
                .as_ref()
                .is_some_and(|v| !v.error.is_empty())
    );
    click(&mut app, "同时修复");
    click(&mut app, "全部升级");
    assert!(app.upgrade_rules.is_none());
    for g in [&app.doc, graph(&app.doc, Some(0))] {
        verify_links(g)?;
        assert_eq!(g["nodes"][1]["type"], "Scale");
    }
    app.history(false);
    assert_eq!(app.doc, doc);
    Ok(())
}

#[test]
fn upgrades_missing_single_widget_and_ambiguous_output() -> Result<()> {
    let old = json!({"nodes":[{"id":30,"type":"T2IAdapterLoader","widgets_values":["local.safetensors"]}],"links":[]});
    let catalog = json!({"ControlNetLoader":{"input":{"required":{"control_net_name":["COMBO",{"options":["local.safetensors"]}]}},"output":["CONTROL_NET"]}});
    let rules = json!({"T2IAdapterLoader":[{"old_node_id":"T2IAdapterLoader","new_node_id":"ControlNetLoader","input_mapping":[{"old_id":"t2i_adapter_name","new_id":"control_net_name"}]}]});
    let next = apply(&old, &catalog, &candidates(&old, &catalog, &rules), false)?;
    assert_eq!(
        next["nodes"][0]["widgets_values"],
        old["nodes"][0]["widgets_values"]
    );
    let (mut doc, cat, rules) = sample()?;
    doc["nodes"][1]["inputs"][0]["link"] = json!(400);
    assert!(apply(&doc, &cat, &candidates(&doc, &cat, &rules), true).is_err());
    Ok(())
}

#[test]
fn upgrades_local_and_reference() -> Result<()> {
    let Ok(base) = std::env::var("BETTER_CUI_TEST_SERVER") else {
        return Ok(());
    };
    if base != "http://127.0.0.1:18189" {
        return Ok(());
    }
    let catalog = backend::catalog(&base)?;
    let rules = backend::replacements(&base)?;
    let (example, _, _) = sample()?;
    let rows = candidates(&example, &catalog, &rules);
    ensure!(rows.len() == 3, "隔离后端缺少升级规则");
    let upgraded = apply(&example, &catalog, &rows, false)?;
    let api = prompt::compile(&upgraded, &catalog)?;
    // 接口图相同仍可能隐藏画布无法重接的问题。模拟原版切换为遮罩后，
    // 下游纯图像输入被释放，缩放输入仍可重新切回图像。
    let mut mask = upgraded.clone();
    assert_eq!(mask["nodes"][2]["inputs"][0]["type"], "IMAGE,MASK");
    assert_eq!(mask["nodes"][2]["outputs"][0]["type"], "IMAGE");
    let added = insert(
        &mut mask,
        prompt::create("SolidMask", &catalog["SolidMask"], [0., 0.]),
    )?;
    connect(&mut mask, (added, 0), (2, 0))?;
    ensure!(
        mask["nodes"][2]["outputs"][0]["type"] == "MASK"
            && mask["nodes"][4]["inputs"][0]["link"].is_null(),
        "不兼容的图像分支未断开"
    );
    verify_links(&mask)?;
    connect(&mut mask, (1, 0), (2, 0))?;
    connect(&mut mask, (2, 0), (4, 0))?;
    verify_links(&mask)?;
    println!(
        "upgrade_resize input=IMAGE,MASK output=IMAGE->MASK->IMAGE incompatible_link=removed restored=ok"
    );
    assert_eq!(api["2"]["inputs"]["upscale_method"], "lanczos");
    assert_eq!(api["3"]["inputs"]["resize_type.multiplier"], 0.5);
    assert_eq!(api["5"]["inputs"]["images.image1"], json!(["4", 0]));
    println!(
        "upgrade_image rules={} edges={} migrated=3",
        rules.as_object().unwrap().len(),
        list(&upgraded["links"]).len()
    );
    if let Some(dir) = std::env::var_os("BETTER_CUI_UPGRADE_CASES") {
        let dir = PathBuf::from(dir);
        save(&upgraded, &dir.join("image.json"))?;
        // 从真实点击得到部分升级文件，让浏览器校验新旧节点混用时的执行图。
        let ctx = egui::Context::default();
        let mut app = App::new(example.clone(), None, String::new());
        app.event(&ctx, Event::Catalog(catalog.clone()));
        app.event(&ctx, Event::Replacements(rules.clone()));
        for label in ["主图  ·  #2", "主图  ·  #5", "升级已选  (2)"] {
            click_upgrade(&ctx, &mut app, label);
        }
        for i in [1, 4] {
            assert_eq!(app.doc["nodes"][i], upgraded["nodes"][i]);
        }
        assert_eq!(app.doc["nodes"][2]["type"], example["nodes"][2]["type"]);
        verify_links(&app.doc)?;
        save(&app.doc, &dir.join("mixed.json"))?;
        for mode in ["on", "off"] {
            let mut doc = empty_workflow();
            for k in ["CLIPLoader", "EmptyImage", "TextGenerate", "PreviewAny"] {
                insert(&mut doc, prompt::create(k, &catalog[k], [0., 0.]))?;
            }
            let m = &catalog["TextGenerate"];
            let n = &mut doc["nodes"][2];
            let keys = prompt::names(n, m);
            n["widgets_values"][keys.iter().position(|k| k == "sampling_mode").unwrap()] =
                json!(mode);
            crate::dynamic::rebuild(n, m, &keys)?;
            let keys = prompt::names(n, m);
            for (k, v) in [
                ("sampling_mode.seed", json!(87321)),
                ("sampling_mode.presence_penalty", json!(0.75)),
                ("prompt", json!("A train crossing a river")),
            ] {
                if let Some(i) = keys.iter().position(|name| name == k) {
                    n["widgets_values"][i] = v
                }
            }
            for (i, k) in [(0, "clip"), (1, "image")] {
                let slot = list(&doc["nodes"][2]["inputs"])
                    .iter()
                    .position(|p| p["name"] == k)
                    .context("缺少端口")?;
                connect(&mut doc, (i, 0), (2, slot))?;
            }
            connect(&mut doc, (2, 0), (3, 0))?;
            let next = apply(&doc, &catalog, &candidates(&doc, &catalog, &rules), false)?;
            let api = prompt::compile(&next, &catalog)?;
            let inputs = &api["3"]["inputs"];
            ensure!(
                inputs["images.image1"] == json!(["2", 0]),
                "图像输入迁移错误"
            );
            if mode == "on" {
                ensure!(
                    inputs["sampling_mode.seed"] == 87321
                        && inputs["sampling_mode.presence_penalty"] == 0.75,
                    "采样控件错位"
                );
            } else {
                ensure!(inputs.get("sampling_mode.seed").is_none(), "未移除采样参数")
            }
            save(&next, &dir.join(format!("text-{mode}.json")))?;
        }
    }
    if let Some(path) = std::env::var_os("BETTER_CUI_TEXT_WORKFLOWS") {
        let mut count = [0; 5];
        for entry in std::fs::read_dir(path)? {
            let path = entry?.path();
            if path
                .extension()
                .is_none_or(|x| !x.eq_ignore_ascii_case("json"))
            {
                continue;
            }
            count[0] += 1;
            let doc = load(&path)?;
            let rows = candidates(&doc, &catalog, &rules);
            if rows.is_empty() {
                continue;
            }
            let next = apply(&doc, &catalog, &rows, true)?;
            count[1] += 1;
            count[2] += rows.len();
            for row in rows {
                let old = &graph(&doc, row.scope)["nodes"][row.index];
                let new = &graph(&next, row.scope)["nodes"][row.index];
                if old["type"] == "TextGenerate" {
                    for (k, v) in old["widgets_values_named"]
                        .as_object()
                        .context("缺少具名控件")?
                    {
                        ensure!(new["widgets_values_named"][k] == *v, "控件未保留 {k}");
                        count[3] += 1;
                    }
                }
                if row.scope.is_some() {
                    count[4] += 1
                }
            }
            if prompt::compile(&doc, &catalog).is_ok() {
                prompt::compile(&next, &catalog)?;
            }
            ensure!(doc == load(&path)?, "源文件已改变");
        }
        println!(
            "upgrade_local files={} eligible={} nodes={} named={} subgraphs={} submitted=0",
            count[0], count[1], count[2], count[3], count[4]
        );
    }
    Ok(())
}

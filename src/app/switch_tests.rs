//! 开关测试只对合成图运行推理。本机图只修改内存副本，日志只输出计数。
use super::*;
use crate::switches::{CLASS, Plan};

fn example() -> Result<V> {
    parse(include_str!("../../examples/status-switch.json"))
}

fn catalog() -> V {
    json!({"EmptyImage":{}, "ImageInvert":{}, "PreviewImage":{"output_node":true,"input":{"required":{"images":["IMAGE"]}}}})
}

fn packed() -> Result<V> {
    let (doc, _) = crate::subgraph::pack(&example()?, None, &[1, 2], &Default::default())?;
    crate::subgraph::promote(&doc, 0, 1, 0, true, &V::Null)
}

#[test]
fn switch_modes_and_offline_diagnosis() -> Result<()> {
    let mut doc = example()?;
    // 过时的 mode 不能让已旁路的节点阻止执行。
    doc["nodes"][1]["mode"] = json!(0);
    let mut m = catalog();
    m.as_object_mut().unwrap().remove("ImageInvert");
    let report = crate::compat::Report::scan(&doc, &m);
    assert!(report.required.is_empty());
    assert_eq!(report.missing.len(), 1);
    assert_eq!(
        prompt::compile(&doc, &m)?["6"]["inputs"]["images"],
        json!(["1", 0])
    );
    doc["nodes"][2]["widgets_values"][0] = json!(true);
    assert!(
        crate::compat::Report::scan(&doc, &m)
            .required
            .contains("ImageInvert")
    );
    let api = prompt::compile(&doc, &catalog())?;
    assert!(api.get("3").is_none());
    assert_eq!(api["6"]["inputs"]["images"], json!(["2", 0]));
    doc["nodes"][2]["widgets_values"] = json!([true, "false → active", "mute"]);
    assert_eq!(Plan::read(&doc)?.reported(None, 1, &V::Null), 2);
    assert!(
        prompt::compile(&doc, &catalog())
            .unwrap_err()
            .to_string()
            .contains("images")
    );
    Ok(())
}

/// 以原版保留的 enabled_out 串联两只开关，检查后一个读取的是原始布尔位。
#[test]
fn switch_chain_and_cycle() -> Result<()> {
    let mut doc = example()?;
    let mut second = doc["nodes"][2].clone();
    second["inputs"][3]["link"] = V::Null;
    second["widgets_values"] = json!([true, "false → active", "mute"]);
    let j = insert(&mut doc, second)?;
    connect(&mut doc, (2, 0), (j, 0))?;
    connect(&mut doc, (0, 0), (j, 3))?;
    assert_eq!(Plan::read(&doc)?.reported(None, 0, &V::Null), 0);
    doc["nodes"][2]["widgets_values"][0] = json!(true);
    assert_eq!(Plan::read(&doc)?.reported(None, 0, &V::Null), 2);
    connect(&mut doc, (j, 0), (2, 0))?;
    assert!(
        prompt::compile(&doc, &catalog())
            .unwrap_err()
            .to_string()
            .contains("循环")
    );
    Ok(())
}

#[test]
fn switch_shared_instance_isolation() -> Result<()> {
    let mut doc = packed()?;
    let host = doc["nodes"][2].clone();
    let input = host["inputs"][0]["link"].clone();
    assert!(!input.is_null());
    let mut instance = host;
    instance["inputs"][0]["link"] = V::Null;
    instance["outputs"][0]["links"] = json!([]);
    instance["widgets_values"][0] = json!(true);
    let copy = insert(&mut doc, instance)?;
    connect(&mut doc, (0, 0), (copy, 0))?;
    let first = format!("{}:2", key(&doc["nodes"][2]["id"]));
    let second = format!("{}:2", key(&doc["nodes"][copy]["id"]));
    let plan = Plan::read(&doc)?;
    let before = doc.clone();
    plan.sync(&mut doc);
    assert_eq!(doc, before);
    let api = prompt::compile(&doc, &catalog())?;
    assert!(api.get(&first).is_none());
    assert_eq!(api[&second]["class_type"], "ImageInvert");
    assert_eq!(api["6"]["inputs"]["images"], json!(["1", 0]));
    Ok(())
}

#[test]
fn switch_edit_links_and_history() -> Result<()> {
    let mut app = App::new(example()?, None, String::new());
    let node = &app.doc["nodes"][2];
    let meta = crate::controls::editor_meta(node, &V::Null);
    let fields = prompt::names(node, meta);
    assert_eq!(fields, ["enabled", "trigger_on", "action"]);
    let new_node = prompt::create(CLASS, meta, [0., 0.]);
    assert_eq!(new_node["inputs"][3]["name"], "target_01");
    let old = app.doc.clone();
    let mut updated = node.clone();
    updated["widgets_values"][0] = json!(true);
    app.apply_widgets(2, updated, &fields)?;
    assert_eq!(app.doc["nodes"][1]["mode"], 0);
    app.history(false);
    assert_eq!(app.doc, old);
    app.action(Action::Connect((Some(0), 0), (Some(2), 4)))?;
    assert_eq!(app.doc["nodes"][2]["inputs"][5]["name"], "target_03");
    let id = app.doc["nodes"][2]["inputs"][4]["link"].clone();
    app.action(Action::Detach(id))?;
    assert_eq!(list(&app.doc["nodes"][2]["inputs"]).len(), 5);
    app.history(false);
    assert_eq!(list(&app.doc["nodes"][2]["inputs"]).len(), 6);
    verify_links(app.g())
}

/// 旧图把文件名填进开关，位置表和具名表同时出错。修复不能改变子图定义或合法布尔值。
#[test]
fn switch_repair_preserves_valid_values() -> Result<()> {
    let mut doc = packed()?;
    let mut n = doc["nodes"][2].clone();
    let fields = prompt::names(&n, &V::Null);
    n["widgets_values"][0] = json!(true);
    assert!(crate::subgraph::repair::suggestions(&doc, &n, &fields).is_empty());
    n["widgets_values"][0] = json!("demo.safetensors");
    n["widgets_values_named"][&fields[0]] = json!("demo.safetensors");
    doc["nodes"][2] = n.clone();
    let changes = crate::subgraph::repair::suggestions(&doc, &n, &fields);
    assert_eq!(changes.len(), 1);
    crate::subgraph::repair::apply(&mut n, changes);
    let mut app = App::new(doc.clone(), None, String::new());
    app.apply_widgets(2, n, &fields)?;
    assert_eq!(app.doc["nodes"][2]["widgets_values"][0], false);
    assert_eq!(
        app.doc["nodes"][2]["widgets_values_named"][&fields[0]],
        false
    );
    assert_eq!(subgraphs(&doc), subgraphs(&app.doc));
    app.history(false);
    assert_eq!(app.doc, doc);
    Ok(())
}

#[test]
fn switch_local_promotions() -> Result<()> {
    let Some(folder) = std::env::var_os("BETTER_CUI_TEXT_WORKFLOWS") else {
        return Ok(());
    };
    let (mut cases, mut targets, mut repaired) = (0, 0, 0);
    for entry in std::fs::read_dir(folder)? {
        let file = entry?.path();
        if !file
            .extension()
            .is_some_and(|e| e.eq_ignore_ascii_case("json"))
        {
            continue;
        }
        let doc = load(&file)?;
        for (sub, g) in subgraphs(&doc).iter().enumerate() {
            for n in list(&g["nodes"]).iter().filter(|n| n["type"] == CLASS) {
                let Some(l) = list(&g["links"]).iter().find(|l| {
                    slot(l, 0) == &n["inputs"][0]["link"] && slot(l, 1) == &g["inputNode"]["id"]
                }) else {
                    continue;
                };
                let Some(index) = list(&doc["nodes"])
                    .iter()
                    .position(|h| h["type"] == g["id"])
                else {
                    continue;
                };
                let mut host = doc["nodes"][index].clone();
                let boundary = &g["inputs"][port(l, 2)?]["name"];
                let fields = prompt::names(&host, &V::Null);
                let Some(i) = fields.iter().position(|k| k == boundary) else {
                    continue;
                };
                let mut app = App::new(doc.clone(), None, String::new());
                if !host["widgets_values"][i].is_boolean() {
                    let proposed = crate::subgraph::repair::suggestions(&doc, &host, &fields);
                    repaired += proposed.len();
                    crate::subgraph::repair::apply(&mut host, proposed);
                    app.apply_widgets(index, host.clone(), &fields)?;
                    assert!(
                        crate::subgraph::repair::suggestions(
                            &app.doc,
                            &app.doc["nodes"][index],
                            &fields
                        )
                        .is_empty()
                    );
                    app.history(false);
                    assert!(app.doc == doc);
                }
                let v = host["widgets_values"][i]
                    .as_bool()
                    .context("开关提升值无法恢复")?;
                let prior = Plan::read(&doc)?;
                host["widgets_values"][i] = json!(!v);
                app.apply_widgets(index, host, &fields)?;
                let mut count = 0;
                for (j, node) in list(&g["nodes"]).iter().enumerate() {
                    let target = list(&g["links"]).iter().any(|l| {
                        slot(l, 1) == &node["id"]
                            && slot(l, 3) == &n["id"]
                            && port(l, 4).unwrap() >= 3
                    });
                    let old = prior.reported(Some(sub), j, node);
                    let new = subgraphs(&app.doc)[sub]["nodes"][j]["mode"]
                        .as_i64()
                        .unwrap_or(0);
                    assert_eq!(old != new, target);
                    count += usize::from(target);
                }
                assert!(count > 0);
                cases += 1;
                targets += count;
                app.history(false);
                assert!(app.doc == doc);
            }
        }
    }
    println!("switch_local promoted={cases} targets={targets} repaired={repaired} undo=match");
    Ok(())
}

#[test]
#[ignore = "需要隔离服务"]
fn switch_upstream_pixels() -> Result<()> {
    let base = std::env::var("BETTER_CUI_TEST_SERVER")?;
    ensure!(base.starts_with("http://127.0.0.1:"), "需要本地服务");
    let ctx = egui::Context::default();
    let mut images = Vec::new();
    for on in [false, true] {
        let mut doc = packed()?;
        doc["nodes"][2]["widgets_values"][0] = json!(on);
        prompt::sync_named(&mut doc["nodes"][2], &V::Null);
        // 故意让保存的模式与开关相反，验证提交时读取的是实例值。
        graph_mut(&mut doc, Some(0))["nodes"][0]["mode"] = json!(if on { 4 } else { 0 });
        save(
            &doc,
            &PathBuf::from(format!("target/switch-packed-{on}.json")),
        )?;
        let mut app = App::new(doc, None, base.clone());
        app.start(true);
        super::tests::wait_for_preview(&ctx, &mut app);
        let path = &app.gallery.nodes["6"][0].original.as_ref().unwrap().path;
        images.push(image::load_from_memory(&std::fs::read(path)?)?.to_rgb8());
    }
    assert_eq!(images[0].dimensions(), (384, 256));
    assert_eq!(images[1].dimensions(), images[0].dimensions());
    assert!(
        images[0]
            .as_raw()
            .iter()
            .zip(images[1].as_raw())
            .all(|(&a, &b)| a.abs_diff(255 - b) <= 1)
    );
    println!(
        "switch_service pixels={} bypass=original active=inverted",
        384 * 256
    );
    Ok(())
}

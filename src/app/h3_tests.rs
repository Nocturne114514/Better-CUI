//! 浏览器对照只导出随项目提供的合成示例。真实文档只读检查具名值和接线。
use super::*;
use crate::h3::{SOL, dense, hint, offline};
const EXAMPLE: &str = include_str!("../../examples/h3-controls.json");

#[test]
fn h3_dense_ranges() {
    let flags = dense(" -1, 2-0, -4--2, 3, , 7,8,99 ", 10).unwrap();
    assert_eq!(
        flags,
        [true, true, true, true, false, false, true, true, true, true]
    );
    assert_eq!(dense("-0", 2).unwrap(), [true, false]);
    assert_eq!(
        dense("-99999999999999999999999999999999-999999999999999999999", 3).unwrap(),
        [true; 3]
    );
    assert_eq!(dense("0,1,3-", 10), Err(3));
    assert_eq!(dense(&"1".repeat(16385), 10), Err(0));
    assert_eq!(dense("", 257), Err(0));
    assert_eq!(dense("-10--7,8-15", 5).unwrap(), [false; 5]);
}

#[test]
fn h3_offline_guard_and_live_catalog() -> Result<()> {
    let doc = parse(EXAMPLE)?;
    for n in list(&doc["nodes"]).iter().skip(1) {
        let m = offline(n).context("离线控件未识别")?;
        let fresh = prompt::create(text(&n["type"]), m, [0., 0.]);
        assert_eq!(prompt::names(n, m), prompt::names(&fresh, m));
        if n["type"] == "ReservedVRAMSetter" {
            assert_eq!(fresh["inputs"][0]["name"], "anything");
            assert_eq!(fresh["widgets_values"][3], "randomize");
        }
        let mut incomplete = n.clone();
        incomplete["widgets_values"].as_array_mut().unwrap().pop();
        assert!(offline(&incomplete).is_none());
        let mut reduced = n.clone();
        reduced["inputs"] = json!([]);
        assert_eq!(offline(&reduced), Some(m));
    }
    let mut sol = doc["nodes"][3].clone();
    sol["inputs"].as_array_mut().unwrap().swap(1, 2);
    assert!(offline(&sol).is_none());
    let mut live = json!({});
    live[SOL] = json!({"input":{"required":{"new_slot":["FLOAT"]}}});
    assert_eq!(
        *crate::controls::editor_meta(&doc["nodes"][3], &live),
        live[SOL]
    );
    assert!(prompt::compile(&doc, &json!({})).is_err());
    Ok(())
}

#[test]
fn h3_wires_and_warnings() -> Result<()> {
    let mut doc = parse(EXAMPLE)?;
    let sol = &mut doc["nodes"][3];
    let keys = prompt::names(sol, offline(sol).unwrap());
    let message = |n: &V| hint(n, &keys, &n["widgets_values"]).unwrap();
    sol["widgets_values"][8] = json!("1,abc");
    assert!(message(sol).1);
    sol["inputs"][9]["link"] = json!(987);
    assert!(!message(sol).1);
    sol["widgets_values"][0] = json!(false);
    assert!(message(sol).0.contains("关闭"));
    sol["inputs"][1]["link"] = json!(777);
    assert!(message(sol).0.contains("上游"));
    let n = json!({"type":"H3ConcatManifest","inputs":[]});
    assert!(
        hint(&n, &["delete_sources".into()], &json!([true]))
            .unwrap()
            .1
    );
    let store = &mut doc["nodes"][4];
    let keys = prompt::names(store, offline(store).unwrap());
    store["widgets_values"][10] = json!("vram");
    assert!(hint(store, &keys, &store["widgets_values"]).unwrap().1);
    Ok(())
}

#[test]
fn h3_inspect_and_undo() -> Result<()> {
    let mut doc = parse(EXAMPLE)?;
    doc["nodes"][3]["widgets_values_named"] = json!({});
    let mut app = App::new(doc.clone(), None, String::new());
    app.inspect_node("4")?;
    assert_eq!(app.canvas.selected.last(), Some(&3));
    assert!(app.inspect_node("77").is_err());
    assert!(app.inspector && app.doc == doc);
    let mut n = doc["nodes"][3].clone();
    let keys = prompt::names(&n, offline(&n).unwrap());
    n["widgets_values"][8] = json!(" -6--1, 2 ");
    app.apply_widgets(3, n, &keys)?;
    assert_eq!(
        app.doc["nodes"][3]["widgets_values_named"]["dense_blocks"],
        " -6--1, 2 "
    );
    verify_links(&app.doc)?;
    app.history(false);
    assert!(app.doc == doc);
    app.history(true);
    assert_eq!(app.doc["nodes"][3]["widgets_values"][8], " -6--1, 2 ");
    Ok(())
}

#[test]
#[ignore = "需要 stage_h3.py 的隔离后端，导出浏览器比对输入"]
fn h3_upstream() -> Result<()> {
    let base = std::env::var("BETTER_CUI_TEST_SERVER")?;
    ensure!(base == "http://127.0.0.1:18189", "需要隔离服务");
    let catalog = backend::catalog(&base)?;
    let mut doc = parse(EXAMPLE)?;
    let mut defaults = json!({});
    for n in list(&doc["nodes"]).iter().skip(1) {
        let name = text(&n["type"]);
        let actual = &catalog[name];
        ensure!(
            actual["python_module"] == "custom_nodes.better_h3_fixture",
            "未安装指定声明"
        );
        let off = offline(n).unwrap();
        assert_eq!(prompt::names(n, actual), prompt::names(n, off));
        assert_eq!(
            prompt::create(name, actual, [0., 0.]),
            prompt::create(name, off, [0., 0.])
        );
        assert_eq!(actual["output_node"], off["output_node"]);
        let new = prompt::create(name, actual, [0., 0.]);
        ensure!(offline(&new).is_some(), "无法重新打开默认参数");
        let inputs: Vec<_> = list(&new["inputs"]).iter().map(|p| &p["name"]).collect();
        let widgets: Vec<_> = prompt::names(&new, actual)
            .iter()
            .zip(list(&new["widgets_values"]))
            .map(|(k, v)| json!([k, v]))
            .collect();
        defaults[name] = json!([class_title(name, actual), inputs, widgets]);
    }
    // 只比较抽象参数与接线数量，不打印文件名、模型名或用户输入。
    if let Some(folder) = std::env::var_os("BETTER_CUI_TEXT_WORKFLOWS") {
        let (mut count, mut fields, mut wired) = (0, 0, 0);
        for entry in std::fs::read_dir(folder)? {
            let path = entry?.path();
            if path.extension().and_then(|s| s.to_str()) != Some("json") {
                continue;
            }
            let d = load(&path)?;
            for g in std::iter::once(&d).chain(subgraphs(&d)) {
                for n in list(&g["nodes"])
                    .iter()
                    .filter(|n| crate::h3::supported(text(&n["type"])))
                {
                    let keys = prompt::names(n, offline(n).context("本机布局不匹配")?);
                    ensure!(
                        keys == prompt::names(n, &catalog[text(&n["type"])]),
                        "本机控件名不符"
                    );
                    for (j, k) in keys.iter().enumerate() {
                        ensure!(
                            n["widgets_values_named"][k] == n["widgets_values"][j],
                            "具名值不一致"
                        );
                        fields += 1;
                    }
                    wired += list(&n["inputs"])
                        .iter()
                        .filter(|p| !p["link"].is_null())
                        .count();
                    count += 1;
                }
            }
        }
        println!("h3_local nodes={count} fields={fields} wired={wired} submitted=0");
    }
    let mut cases = vec![];
    for count in [1, 2, 7, 16, 32, 48, 50, 64, 128, 256] {
        for left in [-800, -51, -24, -1, 0, 1, 9, 12, 49, 90, 512] {
            for right in [-999, -13, -1, 0, 10, 25, 51, 257] {
                let raw = format!(" {left}-{right}, 0,,3, -2--1");
                let indices: Vec<_> = dense(&raw, count)
                    .unwrap()
                    .iter()
                    .enumerate()
                    .filter_map(|(i, b)| b.then_some(i))
                    .collect();
                cases.push(json!([raw, count, indices]));
            }
        }
        for raw in ["--", "2a", "1--", "2,3-", "1.1", "7-9-9", "1,\t2"] {
            assert!(dense(raw, count).is_err());
            cases.push(json!([raw, count, null]));
        }
    }
    let save = |name: &str, v: &V| -> Result<()> {
        std::fs::write(format!("target/h3-{name}.json"), serde_json::to_vec(v)?)?;
        Ok(())
    };
    save("defaults", &defaults)?;
    save("dense", &V::Array(cases))?;
    doc["nodes"][3]["widgets_values"][8] = json!("-5--2,3-1, 0");
    doc["nodes"][4]["widgets_values"][25] = json!("stable_start");
    save("edited", &doc)?;
    let mut bypass = doc.clone();
    bypass["nodes"][3]["mode"] = json!(4);
    save("bypass", &bypass)?;
    let mut b = prompt::create(
        "PrimitiveBoolean",
        &catalog["PrimitiveBoolean"],
        [-390., 230.],
    );
    b["id"] = json!(8);
    b["widgets_values"] = json!([false]);
    doc["nodes"].as_array_mut().unwrap().push(b);
    doc["last_node_id"] = json!(8);
    for i in [3, 4] {
        connect(&mut doc, (7, 0), (i, 1))?;
    }
    verify_links(&doc)?;
    let api = prompt::compile(&doc, &catalog)?;
    assert_eq!(api["4"]["inputs"]["enabled"], json!(["8", 0]));
    save("linked", &doc)?;
    Ok(())
}

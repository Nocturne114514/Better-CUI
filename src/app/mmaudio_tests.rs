//! 全部浏览器测试只使用随项目提供的合成图。用户图在内存中查看，
//! 只输出匹配计数，不记录模型文件、提示词或路径。
use super::tests::{gesture, tick};
use super::*;
use crate::mmaudio::{offline, supported};

const EXAMPLE: &str = include_str!("../../examples/mmaudio.json");

#[test]
fn mmaudio_offline_layout_and_guards() -> Result<()> {
    let doc = parse(EXAMPLE)?;
    verify_links(&doc)?;
    for node in list(&doc["nodes"])
        .iter()
        .filter(|n| supported(text(&n["type"])))
    {
        let class = text(&node["type"]);
        let m = offline(node).context("未识别标准 MMAudio 布局")?;
        let keys = prompt::names(node, m);
        let fresh = prompt::create(class, m, [0., 0.]);
        assert_eq!(keys, prompt::names(&fresh, m));
        assert!(offline(&fresh).is_some());
        let mut compressed = node.clone();
        compressed["inputs"]
            .as_array_mut()
            .unwrap()
            .retain(|p| p["widget"].is_null());
        compressed["widgets_values_named"] = V::Object(
            keys.iter()
                .enumerate()
                .rev()
                .map(|(i, k)| (k.clone(), node["widgets_values"][i].clone()))
                .collect(),
        );
        assert!(offline(&compressed).is_some());
        assert_eq!(prompt::names(&compressed, &V::Null), keys);
        compressed["widgets_values"].as_array_mut().unwrap().pop();
        assert!(offline(&compressed).is_none());
        let mut live = json!({});
        live[class] = json!({"input":{"required":{"different":["FLOAT"]}}});
        assert_eq!(*crate::controls::editor_meta(node, &live), live[class]);
    }
    let mut sampler = doc["nodes"][4].clone();
    sampler["widgets_values"][4] = json!("unknown");
    assert!(offline(&sampler).is_none());
    let mut feature = doc["nodes"][2].clone();
    feature["inputs"].as_array_mut().unwrap().swap(1, 2);
    assert!(offline(&feature).is_none());
    for class in ["MMAudioMuxToSource", "MMAudioTimelineSampler"] {
        assert!(!supported(class));
    }
    assert!(prompt::compile(&doc, &json!({})).is_err());
    Ok(())
}

/// 走原生画布命中逻辑，确认两个多行输入的编辑器不会遮挡相邻开关。
#[test]
fn mmaudio_edits_preserve_ports() -> Result<()> {
    let ctx = egui::Context::default();
    let doc = parse(EXAMPLE)?;
    let mut a = App::new(doc.clone(), None, String::new());
    for _ in 0..3 {
        tick(&ctx, &mut a, vec![]);
    }
    let fields = a
        .canvas
        .fields
        .iter()
        .filter(|f| f.node == 4)
        .map(|f| (f.slot, f.rect))
        .collect::<Vec<_>>();
    assert_eq!(fields.len(), 2);
    assert_eq!((fields[0].0, fields[1].0), (5, 6));
    assert!(!fields[0].1.intersects(fields[1].1));
    // 文档 pos 是标题栏底部，控件行相对于包括标题的外框排列。
    let top = crate::canvas::bounds(&doc["nodes"][2]).min;
    let point = (top + egui::vec2(24., 45. + 22. * 4.)) * a.canvas.zoom + a.canvas.offset;
    gesture(&ctx, &mut a, point, point);
    assert_eq!(a.doc["nodes"][2]["widgets_values"][3], "16k");
    assert_eq!(a.doc["links"], doc["links"]);
    a.history(false);
    assert!(a.doc == doc);
    let mut n = doc["nodes"][4].clone();
    let keys = prompt::names(&n, offline(&n).unwrap());
    n["widgets_values"][3] = json!(u64::MAX);
    n["widgets_values"][5] = json!("风声\n雨声");
    a.apply_widgets(4, n, &keys)?;
    assert_eq!(
        a.doc["nodes"][4]["widgets_values"][6],
        doc["nodes"][4]["widgets_values"][6]
    );
    let parsed = parse(&serde_json::to_string(&a.doc)?)?;
    verify_links(&parsed)?;
    assert_eq!(parsed["nodes"][4]["widgets_values"][3], json!(u64::MAX));
    a.history(false);
    assert!(a.doc == doc);
    Ok(())
}

#[test]
#[ignore = "需要 stage_mmaudio.py 和隔离后端，导出浏览器比对输入"]
fn mmaudio_upstream() -> Result<()> {
    let base = std::env::var("BETTER_CUI_TEST_SERVER")?;
    ensure!(base == "http://127.0.0.1:18189", "需要隔离服务");
    let catalog = backend::catalog(&base)?;
    let doc = parse(EXAMPLE)?;
    let mut defaults = json!({});
    for n in list(&doc["nodes"])
        .iter()
        .filter(|n| supported(text(&n["type"])))
    {
        let class = text(&n["type"]);
        let live = &catalog[class];
        ensure!(
            live["python_module"] == "custom_nodes.better_mmaudio_fixture",
            "缺少 MMAudio 声明"
        );
        let m = offline(n).context("缺少离线布局")?;
        let fresh = prompt::create(class, live, [0., 0.]);
        assert_eq!(fresh, prompt::create(class, m, [0., 0.]));
        assert_eq!(class_title(class, m), class_title(class, live));
        for (k, spec) in prompt::fields(m) {
            let actual = prompt::spec(live, k);
            assert_eq!(spec[0], actual[0]);
            for field in ["min", "max", "default", "step", "multiline"] {
                assert_eq!(spec[1][field], actual[1][field]);
            }
        }
        let inputs = list(&fresh["inputs"])
            .iter()
            .map(|p| &p["name"])
            .collect::<Vec<_>>();
        let widgets = prompt::names(&fresh, m)
            .iter()
            .zip(list(&fresh["widgets_values"]))
            .map(|(k, v)| json!([k, v]))
            .collect::<Vec<_>>();
        defaults[class] = json!([class_title(class, m), inputs, widgets]);
    }
    assert_eq!(defaults.as_object().unwrap().len(), 4);
    let save = |name: &str, value: &V| -> Result<()> {
        std::fs::write(
            format!("target/mmaudio-{name}.json"),
            serde_json::to_vec(value)?,
        )?;
        Ok(())
    };
    save("defaults", &defaults)?;
    let mut edited = doc.clone();
    edited["nodes"][2]["widgets_values"][3] = json!("16k");
    edited["nodes"][4]["widgets_values"] = json!([
        3.75,
        14,
        3.25,
        512,
        "increment",
        "风声\n树叶",
        "近距离对白",
        true,
        false
    ]);
    save("edited", &edited)?;
    let mut unwired = doc.clone();
    for link in [2, 4] {
        disconnect(&mut unwired, &json!(link));
    }
    verify_links(&unwired)?;
    save("unwired", &unwired)?;
    let mut linked = doc.clone();
    let mut string = prompt::create(
        "PrimitiveStringMultiline",
        &catalog["PrimitiveStringMultiline"],
        [-450., 0.],
    );
    string["id"] = json!(7);
    string["widgets_values"] = json!(["linked"]);
    linked["nodes"].as_array_mut().unwrap().push(string);
    linked["last_node_id"] = json!(7);
    connect(&mut linked, (6, 0), (4, 7))?;
    verify_links(&linked)?;
    let api = prompt::compile(&linked, &catalog)?;
    assert_eq!(api["5"]["inputs"]["prompt"], json!(["7", 0]));
    assert!(api["5"]["inputs"].get("control_after_generate").is_none());
    save("linked", &linked)?;

    if let Some(folder) = std::env::var_os("BETTER_CUI_TEXT_WORKFLOWS") {
        let (mut count, mut fields) = (0, 0);
        for entry in std::fs::read_dir(folder)? {
            let path = entry?.path();
            if path.extension().and_then(|s| s.to_str()) != Some("json") {
                continue;
            }
            let d = load(&path)?;
            for g in std::iter::once(&d).chain(subgraphs(&d)) {
                for n in list(&g["nodes"])
                    .iter()
                    .filter(|n| supported(text(&n["type"])))
                {
                    let keys = prompt::names(n, offline(n).context("本机布局不符")?);
                    ensure!(
                        keys == prompt::names(n, &catalog[text(&n["type"])]),
                        "控件不符"
                    );
                    for (i, k) in keys.iter().enumerate() {
                        if let Some(v) = n["widgets_values_named"].get(k) {
                            ensure!(*v == n["widgets_values"][i], "具名值不一致");
                        }
                        fields += 1;
                    }
                    count += 1;
                }
            }
        }
        println!("mmaudio_local nodes={count} fields={fields} submitted=0");
    }
    Ok(())
}

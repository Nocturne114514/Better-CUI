//! 具名副本刻意按字母排序，定义顺序为宽度、说明、高度。只在隔离后端执行合成图。
use super::tests::{drain_requests, tick};
use super::*;
use crate::subgraph::ports::{Change, edit};
use egui::Context;

const EXAMPLE: &str = include_str!("../../examples/boundary-fields.json");

#[test]
fn boundary_order_moves_and_unpack() -> Result<()> {
    for compressed in [false, true] {
        let mut doc = parse(EXAMPLE)?;
        if compressed {
            doc["nodes"][1]["inputs"]
                .as_array_mut()
                .unwrap()
                .truncate(1);
        }
        let host = &doc["nodes"][1];
        let def = &subgraphs(&doc)[0];
        assert_eq!(
            prompt::instance_names(def, host),
            ["width", "value", "height"]
        );
        let moved = edit(&doc, 0, true, 3, &Change::Move(1))?;
        let node = &moved["nodes"][1];
        assert_eq!(
            prompt::instance_names(&subgraphs(&moved)[0], node),
            ["height", "width", "value"]
        );
        assert_eq!(
            node["widgets_values"],
            json!([256, 448, host["widgets_values"][1]])
        );
        let restored = edit(&moved, 0, true, 1, &Change::Move(3))?;
        assert_eq!(restored, doc);
        let removed = edit(&doc, 0, true, 1, &Change::Remove)?;
        assert_eq!(
            removed["nodes"][1]["widgets_values"],
            json!([host["widgets_values"][1], 256])
        );
        assert!(
            removed["nodes"][1]["widgets_values_named"]
                .get("width")
                .is_none()
        );
        let (expanded, _) = crate::subgraph::unpack(&doc, None, &[1], &V::Null)?;
        verify_links(&expanded)?;
        let inner = |class: &str| {
            list(&expanded["nodes"])
                .iter()
                .find(|n| n["type"] == class)
                .unwrap()
        };
        assert_eq!(
            inner("ImageScale")["widgets_values"],
            json!(["bilinear", 448, 256, "disabled"])
        );
        assert_eq!(
            inner("PrimitiveStringMultiline")["widgets_values"][0],
            host["widgets_values"][1]
        );
        let mut app = App::new(doc.clone(), None, String::new());
        let fields = prompt::instance_names(def, host);
        let mut changed = host.clone();
        changed["widgets_values"][0] = json!(576);
        app.apply_widgets(1, changed, &fields)?;
        let named = &app.doc["nodes"][1]["widgets_values_named"];
        assert_eq!(named["width"], 576);
        assert_eq!(named["height"], 256);
        app.history(false);
        assert_eq!(app.doc, doc);
    }
    Ok(())
}

/// 实例有旧别名时不能按显示标签寻址。旧版本若按另一种顺序保存了完整、
/// 自洽的表，或有私有字段，不能强制重排。
#[test]
fn boundary_alias_and_historical_order() -> Result<()> {
    let doc = parse(EXAMPLE)?;
    let g = &subgraphs(&doc)[0];
    let mut n = doc["nodes"][1].clone();
    n["inputs"][1]["widget"]["name"] = json!("wide");
    n["widgets_values_named"]
        .as_object_mut()
        .unwrap()
        .remove("width");
    n["widgets_values_named"]["wide"] = json!(448);
    assert_eq!(prompt::instance_names(g, &n), ["wide", "value", "height"]);
    assert!(matches!(prompt::boundary_input(g,&n,1),prompt::Boundary::Value(Some(v)) if v==448));
    n["widgets_values"].as_array_mut().unwrap().swap(0, 2);
    assert_eq!(prompt::instance_names(g, &n), ["height", "value", "wide"]);
    n["widgets_values_named"]["extra"] = json!("private");
    n["widgets_values"]
        .as_array_mut()
        .unwrap()
        .push(json!("private"));
    assert_eq!(
        prompt::instance_names(g, &n),
        ["height", "value", "wide", "extra"]
    );
    Ok(())
}

/// 实际文档只在内存副本上排序、压缩端口和展开，日志不输出路径、标签或值。
#[test]
fn boundary_sort_local() -> Result<()> {
    let Some(dir) = std::env::var_os("BETTER_CUI_TEXT_WORKFLOWS") else {
        return Ok(());
    };
    let (mut instances, mut fields, mut reordered, mut flat) = (0, 0, 0, 0);
    for item in std::fs::read_dir(dir)? {
        let path = item?.path();
        if path.extension().and_then(|s| s.to_str()) != Some("json") {
            continue;
        }
        let doc = load(&path)?;
        for scope in std::iter::once(None).chain((0..subgraphs(&doc).len()).map(Some)) {
            for (i, n) in list(&graph(&doc, scope)["nodes"]).iter().enumerate() {
                let Some(def) = subgraphs(&doc).iter().find(|g| g["id"] == n["type"]) else {
                    continue;
                };
                let mut sorted = doc.clone();
                let host = &mut graph_mut(&mut sorted, scope)["nodes"][i];
                let Some(named) = host["widgets_values_named"].as_object_mut() else {
                    continue;
                };
                if named.len() < 2 {
                    continue;
                }
                let before = prompt::instance_names(def, n);
                named.sort_keys();
                reordered += named.keys().zip(&before).filter(|(a, b)| a != b).count();
                ensure!(
                    prompt::instance_names(def, host) == before,
                    "重排导致实例参数错位"
                );
                let mut compressed = host.clone();
                compressed["inputs"]
                    .as_array_mut()
                    .unwrap()
                    .retain(|p| p["widget"].is_null() || !p["link"].is_null());
                ensure!(
                    prompt::instance_names(def, &compressed) == before,
                    "压缩后参数错位"
                );
                let check = |n: &V| {
                    (0..list(&def["inputs"]).len())
                        .map(|j| match prompt::boundary_input(def, n, j) {
                            prompt::Boundary::Link(l) => json!([true, l]),
                            prompt::Boundary::Value(v) => json!([false, v]),
                        })
                        .collect::<Vec<_>>()
                };
                ensure!(
                    check(n) == check(host) && check(n) == check(&compressed),
                    "执行参数发生变化"
                );
                instances += 1;
                fields += before.len();
                if let Ok((expected, _)) = crate::subgraph::unpack(&doc, scope, &[i], &V::Null) {
                    let (actual, _) = crate::subgraph::unpack(&sorted, scope, &[i], &V::Null)?;
                    ensure!(expected == actual, "排序后展开不一致");
                    flat += 1;
                }
            }
        }
    }
    println!(
        "boundary_local instances={instances} fields={fields} reordered={reordered} unpacked={flat} submitted=0"
    );
    Ok(())
}

#[test]
#[ignore = "只向本机隔离服务提交合成子图，检查文本与图像两个分支"]
fn boundary_execution_and_edit() -> Result<()> {
    let base = std::env::var("BETTER_CUI_TEST_SERVER")?;
    ensure!(base == "http://127.0.0.1:18189", "需隔离服务");
    let ctx = Context::default();
    let mut app = App::new(parse(EXAMPLE)?, None, base);
    app.start(true);
    drain_requests(&ctx, &mut app);
    ensure!(app.status.starts_with("完成"), "{}", app.status);
    assert_eq!(app.gallery.nodes["3"][0].thumb.resolution(), [448, 256]);
    assert!(app.gallery.text["2:8"].contains("反相"));
    tick(&ctx, &mut app, vec![]);
    assert!(app.canvas.fields.iter().any(|f| f.node == 1 && f.slot == 1));
    println!("boundary_execution width=448 height=256 text=match");
    Ok(())
}

//! 从原版独立测出的手柄偏移、端口位置和重叠顺序。只导出合成样本，
//! 让浏览器从相同初始文档用真实鼠标复现每一步，无须接触用户目录。
use super::*;
use crate::routes::Routes;

const SAMPLE: &str = include_str!("../../examples/reroute-branches.json");

/// 命中的点可能与用于定位的点不同。用最终连线和位置判断实际命中者。
fn drag(doc: &V, id: u64, side: &str, target: u64, z: f32, winner: u64) -> Result<V> {
    let lookup = |g: &V| {
        list(&g["extra"]["reroutes"])
            .iter()
            .find(|p| p["id"] == id)
            .unwrap()["pos"]
            .clone()
    };
    let [x, y] = pair(&lookup(doc));
    let direction = side;
    let side = direction.strip_prefix("drop-").unwrap_or(direction);
    let (dx, tx, ty) = match (side, target) {
        ("left", 2) => (-16.65, 222., 232.),
        ("left", 1) => (-16.65, 222., 15.),
        ("right", 8) => (16.65, 948., -142.),
        ("body", _) => (0., x + 60., y + 60.),
        _ => unreachable!(),
    };
    let ctx = Context::default();
    let mut app = App::new(doc.clone(), None, String::new());
    for _ in 0..3 {
        tick(&ctx, &mut app, vec![]);
    }
    app.canvas.zoom = z;
    let (from, to) = if direction != side {
        // 让两端都在视口内，防止误测自动平移或滚动条。
        app.canvas.offset = vec2(630. - (x + tx) * z * 0.5, 450. - (y + ty) * z * 0.5);
        (point(&app, tx, ty), point(&app, x, y))
    } else {
        app.canvas.offset = vec2(540. - x * z, 460. - y * z);
        (point(&app, x + dx, y), point(&app, tx, ty))
    };
    tick(&ctx, &mut app, vec![Input::PointerMoved(from)]);
    gesture(&ctx, &mut app, from, to);
    assert!(app.search.is_none(), "松手时把分线点当成了空白");
    verify_links(app.g())?;
    let after = app.doc.clone();
    let paths = Routes::read(&after)?;
    let detail = format!(
        "point={id} side={direction} target={target} winner={winner} zoom={z} status={}",
        app.status
    );
    let mark = paths.points.iter().find(|p| p["id"] == winner).unwrap();
    if side == "left" && target == 1 && winner == 1 {
        assert!(doc == &after && app.undo.is_empty(), "{detail}");
    } else {
        assert_eq!(app.undo.len(), 1, "{detail}");
        match side {
            "body" => assert_eq!(pair(&mark["pos"]), [tx, ty], "{detail}"),
            "right" => {
                assert_eq!(
                    paths.paths.last().unwrap().last(),
                    Some(&winner),
                    "{detail}"
                );
                assert_eq!(list(&after["links"]).last().unwrap()[3], 8);
            }
            _ => {
                assert!(mark["parentId"].is_null(), "{detail}");
                // 不经过所选点的普通支路必须逐字段保持原样，包括边号。
                for edge in list(&doc["links"]) {
                    let changed = list(&doc["extra"]["reroutes"])
                        .iter()
                        .find(|p| p["id"] == winner)
                        .unwrap()["linkIds"]
                        .as_array()
                        .unwrap()
                        .contains(&edge[0]);
                    let current = list(&after["links"])
                        .iter()
                        .find(|l| l[3] == edge[3] && l[4] == edge[4])
                        .unwrap();
                    if changed {
                        assert_eq!(current[1], target, "{detail}");
                        assert_ne!(current[0], edge[0]);
                    } else {
                        assert_eq!(current, edge, "{detail}");
                    }
                }
            }
        }
        app.history(false);
        assert_eq!(&app.doc, doc);
        app.history(true);
        assert_eq!(app.doc, after);
    }
    Ok(json!({"before":doc,"point":id,"side":direction,"target":target,"zoom":z,"after":after}))
}

#[test]
fn reroute_handles() -> Result<()> {
    let doc = parse(SAMPLE)?;
    let mut cases = vec![];
    for id in 1..=3 {
        for z in [0.75, 1.] {
            cases.push(drag(&doc, id, "left", 2, z, id)?);
            cases.push(drag(&doc, id, "right", 8, z, id)?);
        }
    }
    for id in [1, 2] {
        cases.push(drag(&doc, id, "left", 1, 1., id)?);
    }
    let mut isolated = doc.clone();
    isolated["extra"]["reroutes"][2]
        .as_object_mut()
        .unwrap()
        .remove("parentId");
    isolated["extra"]["reroutes"][0]["linkIds"] = json!([2]);
    let split = drag(&isolated, 2, "left", 2, 1., 2)?;
    assert_eq!(split["after"]["floatingLinks"][0]["parentId"], 1);
    cases.push(split);
    let mut shared = doc.clone();
    shared["last_link_id"] = json!(10);
    shared["floatingLinks"] = json!([{"id":10,"origin_id":1,"origin_slot":0,"target_id":-1,"target_slot":-1,"type":"IMAGE","parentId":4}]);
    shared["extra"]["reroutes"].as_array_mut().unwrap().push(
        json!({"id":4,"pos":[400,10],"parentId":2,"linkIds":[],"floating":{"slotType":"output"}}),
    );
    for id in [1, 2] {
        let moved = drag(&shared, id, "left", 2, 1., id)?;
        assert_eq!(moved["after"]["floatingLinks"][0]["origin_id"], 2);
        cases.push(moved);
    }
    for other in [1, 3] {
        let mut stack = doc.clone();
        stack["extra"]["reroutes"][other - 1]["pos"] = json!([484, 120]);
        for _ in 0..2 {
            let first = list(&stack["extra"]["reroutes"])
                .iter()
                .find(|p| p["pos"] == json!([484, 120]))
                .unwrap()["id"]
                .as_u64()
                .unwrap();
            cases.push(drag(&stack, 2, "body", 8, 1., first)?);
            cases.push(drag(&stack, 2, "right", 8, 1., 2)?);
            cases.push(drag(&stack, 2, "left", 2, 1., 2)?);
            stack["extra"]["reroutes"].as_array_mut().unwrap().reverse();
        }
    }
    for swap_points in [false, true] {
        for swap_links in [false, true] {
            let mut tips = doc.clone();
            tips["last_link_id"] = json!(9);
            tips["floatingLinks"] = json!([]);
            for id in [1, 2] {
                tips["floatingLinks"].as_array_mut().unwrap().push(json!({"id":7+id,"origin_id":id,"origin_slot":0,"target_id":-1,"target_slot":-1,"type":"IMAGE","parentId":3+id}));
                tips["extra"]["reroutes"].as_array_mut().unwrap().push(json!({"id":3+id,"pos":[400,252],"linkIds":[],"floating":{"slotType":"output"}}));
            }
            if swap_points {
                tips["extra"]["reroutes"].as_array_mut().unwrap().reverse();
            }
            if swap_links {
                tips["floatingLinks"].as_array_mut().unwrap().reverse();
            }
            cases.push(drag(
                &tips,
                4,
                "body",
                8,
                1.,
                if swap_points { 5 } else { 4 },
            )?);
            cases.push(drag(
                &tips,
                4,
                "right",
                8,
                1.,
                if swap_links { 5 } else { 4 },
            )?);
        }
    }
    // 反向从端口出发。未接线的预览可以直接从输入拖线，其他节点的
    // 已占用输入仍按移动已有线处理。两种方向在同一批样本里对照原版。
    let mut empty = doc.clone();
    disconnect(&mut empty, &json!(7));
    for z in [0.55, 1., 1.5] {
        for id in 1..=3 {
            cases.push(drag(&doc, id, "drop-left", 2, z, id)?);
            cases.push(drag(&doc, id, "drop-left", 1, z, id)?);
            cases.push(drag(&empty, id, "drop-right", 8, z, id)?);
        }
    }
    if std::env::var("BETTER_CUI_FORK_EXPORT").as_deref() == Ok("1") {
        std::fs::write("target/fork-cases.json", serde_json::to_vec(&cases)?)?;
    }
    println!(
        "reroute_handles cases={} undo=match redo=match siblings=match",
        cases.len()
    );
    Ok(())
}

/// 与 opposing_tips.py 使用相同世界坐标。两个热区相交时不能按距离抢线，
/// 也不能把“拖动圆心”误判为从另一根线接续。
#[test]
fn reroute_opposing_tips() -> Result<()> {
    let mut cases = 0;
    let mut bodies = 0;
    for z in [1., 0.55, 1.5] {
        for (gap, dx) in [
            (16.65, 16.65),
            (24., 16.65),
            (24., 12.),
            (33.3, 16.65),
            (40., 16.65),
            (40., 23.35),
            (48., 24.),
        ] {
            for flip in [false, true] {
                let mut doc = parse(include_str!("../../examples/floating.json"))?;
                doc["extra"]["reroutes"][2]["pos"] = json!([440. + gap, 24.]);
                if flip {
                    doc["floatingLinks"].as_array_mut().unwrap().reverse();
                }
                let ctx = Context::default();
                let mut app = App::new(doc.clone(), None, String::new());
                for _ in 0..3 {
                    tick(&ctx, &mut app, vec![]);
                }
                app.canvas.zoom = z;
                app.canvas.offset = vec2(660. - 440. * z, 420. - 24. * z);
                let from = point(&app, 440. + dx, 24.);
                let to = if flip {
                    point(&app, 222., 232.)
                } else {
                    point(&app, 628., 155.)
                };
                tick(&ctx, &mut app, vec![Input::PointerMoved(from)]);
                gesture(&ctx, &mut app, from, to);
                verify_links(app.g())?;
                let routes = Routes::read(app.g())?;
                assert_eq!(app.undo.len(), 1, "gap={gap} dx={dx} flip={flip} z={z}");
                if gap - dx <= 10. {
                    bodies += 1;
                    assert_eq!(routes.floating.len(), 2);
                    assert_eq!(app.g()["links"], doc["links"]);
                    assert_ne!(
                        app.g()["extra"]["reroutes"][2]["pos"],
                        doc["extra"]["reroutes"][2]["pos"]
                    );
                } else {
                    assert_eq!(routes.floating.len(), 1);
                    assert_eq!(routes.floating[0].link["id"], if flip { 6 } else { 7 });
                    assert_eq!(
                        routes.paths.last(),
                        Some(&if flip { vec![3] } else { vec![1, 2] })
                    );
                }
                let after = app.doc.clone();
                app.history(false);
                assert_eq!(app.doc, doc);
                app.history(true);
                assert_eq!(app.doc, after);
                cases += 1;
            }
        }
    }
    println!(
        "opposing_rust cases={cases} bodies={bodies} wires={} zooms=3 undo=match redo=match",
        cases - bodies
    );
    Ok(())
}

/// 反向拖到公共点时类型不兼容，或任一分支会形成自连，都不能误开搜索或修改另一支。
#[test]
fn reroute_drop_rejects_incompatible_and_self() -> Result<()> {
    for source in [(222., 449.), (858., 155.)] {
        let ctx = Context::default();
        let doc = parse(SAMPLE)?;
        let mut app = App::new(doc.clone(), None, String::new());
        for _ in 0..3 {
            tick(&ctx, &mut app, vec![]);
        }
        app.canvas.zoom = 1.;
        app.canvas.offset = vec2(140., 220.);
        let from = point(&app, source.0, source.1);
        let to = point(&app, 325., 110.);
        tick(&ctx, &mut app, vec![Input::PointerMoved(from)]);
        gesture(&ctx, &mut app, from, to);
        assert!(app.doc == doc && app.undo.is_empty() && app.search.is_none());
    }
    Ok(())
}

#[test]
fn reroute_metadata_and_atomic_rejection() -> Result<()> {
    let action = |n| Action::Relink(crate::relink::LinkStart::Upstream(1), (Some(n), 0));
    let mut doc = parse(SAMPLE)?;
    doc["extra"]["linkExtensions"][0]["custom"] = json!("keep");
    let mut app = App::new(doc.clone(), None, String::new());
    for n in [2, 4] {
        assert!(app.action(action(n)).is_err());
        assert_eq!(app.doc, doc);
        assert!(app.undo.is_empty() && app.redo.is_empty());
    }
    app.action(action(1))?;
    assert!(
        list(&app.doc["extra"]["linkExtensions"])
            .iter()
            .any(|e| e["id"] == 8 && e["custom"] == "keep")
    );
    // v1 的 parentId 和扩展属性直接附在线对象上。
    doc["version"] = json!(1);
    doc["state"] = json!({"lastLinkId":7});
    doc["reroutes"] = doc["extra"]["reroutes"].clone();
    doc["extra"] = json!({});
    for l in doc["links"].as_array_mut().unwrap() {
        *l = json!({"id":l[0],"origin_id":l[1],"origin_slot":l[2],"target_id":l[3],"target_slot":l[4],"type":l[5]});
    }
    doc["links"][1]["parentId"] = json!(2);
    doc["links"][1]["custom"] = json!("keep");
    doc["links"][5]["parentId"] = json!(3);
    crate::routes::upstream::replace(&mut doc, 1, (Some(1), 0))?;
    assert!(
        list(&doc["links"])
            .iter()
            .any(|l| l["id"] == 8 && l["parentId"] == 2 && l["custom"] == "keep")
    );
    Ok(())
}

/// 直接预览最能暴露误改同一输出下其他支路的问题。用固定颜色验证
/// 三个输出，再将另一根手柄接到独立预览，排除沿用上一轮缓存的假通过。
#[test]
#[ignore = "需要 18189 隔离后端，只运行合成纯色图"]
fn reroute_branch_previews() -> Result<()> {
    let base = std::env::var("BETTER_CUI_TEST_SERVER")?;
    ensure!(base == "http://127.0.0.1:18189", "仅运行于隔离测试服务");
    let doc = parse(SAMPLE)?;
    let left = drag(&doc, 1, "left", 2, 1., 1)?;
    let right = drag(&left["after"], 2, "right", 8, 1., 2)?;
    let reverse = drag(&doc, 1, "drop-left", 2, 1., 1)?;
    assert_eq!(reverse["after"], left["after"]);
    let mut empty = reverse["after"].clone();
    disconnect(&mut empty, &json!(7));
    let attached = drag(&empty, 2, "drop-right", 8, 1., 2)?;
    assert_eq!(attached["after"], right["after"]);
    for (workflow, expected) in [(&reverse["after"], 1), (&attached["after"], 2)] {
        let ctx = Context::default();
        let mut app = App::new(workflow.clone(), None, base.clone());
        app.start(true);
        wait_for_preview(&ctx, &mut app);
        for (id, source) in [("6", 2), ("7", 2), ("8", expected)] {
            let path = &app.gallery.nodes[id][0].original.as_ref().unwrap().path;
            let image = image::load_from_memory(&std::fs::read(path)?)?.to_rgb8();
            assert_eq!(image.dimensions(), (768, 512));
            let color = doc["nodes"][source - 1]["widgets_values"][3]
                .as_u64()
                .unwrap() as u32;
            let rgb = color.to_be_bytes();
            // 合成节点的浮点混合再量化到 8 位会有一个灰阶的截断差。
            let error = image
                .pixels()
                .flat_map(|p| p.0.into_iter().zip(&rgb[1..]).map(|(a, b)| a.abs_diff(*b)))
                .max()
                .unwrap();
            assert!(error <= u8::from(id == "6"), "node={id} error={error}");
            println!(
                "reroute_preview independent_source={expected} node={id} pixels={} max_channel_delta={error}",
                image.width() * image.height()
            );
        }
    }
    Ok(())
}

/// 按下圆心和从端口拖回圆心都采用文档顺序。侧边手柄采用可见顺序并区分
/// 方向。即使第一枚圆心不兼容，也不能穿透它改动后面恰好兼容的分支。
#[test]
fn stacked_reroute_gestures() -> Result<()> {
    let sample = parse(include_str!("../../examples/stacked-reroutes.json"))?;
    let mut cases = vec![];
    let mut unchanged = 0;
    for (first, rotation) in [(2, 0), (2, 1), (2, 2), (6, 0), (5, 2)] {
        let mut doc = sample.clone();
        let marks = doc["extra"]["reroutes"].as_array_mut().unwrap();
        let index = marks.iter().position(|p| p["id"] == first).unwrap();
        marks.swap(0, index);
        doc["floatingLinks"]
            .as_array_mut()
            .unwrap()
            .rotate_left(rotation);
        for z in [0.55, 1., 1.5] {
            for mode in ["body", "left", "right", "drop-left", "drop-right"] {
                let mut a = App::new(doc.clone(), None, String::new());
                let ctx = Context::default();
                for _ in 0..3 {
                    tick(&ctx, &mut a, vec![]);
                }
                let center = egui::pos2(484., 120.);
                let left = mode.ends_with("left");
                let body = mode == "body";
                let dst = if body {
                    center + vec2(60., 60.)
                } else if left {
                    egui::pos2(222., 232.)
                } else {
                    egui::pos2(948., -142.)
                };
                a.canvas.zoom = z;
                a.canvas.offset = vec2(640., 420.) - (center.to_vec2() + dst.to_vec2()) * (z * 0.5);
                let dx = if body || mode.starts_with("drop") {
                    0.
                } else if left {
                    -16.65
                } else {
                    16.65
                };
                let mut from = point(&a, center.x + dx, center.y);
                let mut to = point(&a, dst.x, dst.y);
                if mode.starts_with("drop") {
                    std::mem::swap(&mut from, &mut to);
                }
                tick(&ctx, &mut a, vec![Input::PointerMoved(from)]);
                gesture(&ctx, &mut a, from, to);
                let after = a.doc.clone();
                let detail = format!("mode={mode} first={first} rotation={rotation} scale={z}");
                assert!(a.search.is_none(), "{detail}");
                verify_links(&after)?;
                let paths = Routes::read(&after)?;
                let blocked =
                    mode == "drop-left" && first == 5 || mode == "drop-right" && first == 6;
                if blocked {
                    assert!(a.undo.is_empty() && after == doc, "{detail}");
                    unchanged += 1;
                } else {
                    assert_eq!(a.undo.len(), 1, "{detail}");
                    if body {
                        assert_eq!(pair(&paths.points[0]["pos"]), [544., 180.], "{detail}");
                        assert_eq!(after["links"], doc["links"]);
                    } else {
                        let winner = match mode {
                            "left" => 6,
                            "right" => {
                                if rotation == 1 {
                                    5
                                } else {
                                    4
                                }
                            }
                            _ => first,
                        };
                        assert_eq!(
                            paths.paths.last().unwrap().last(),
                            Some(&winner),
                            "{detail}"
                        );
                        assert_eq!(
                            paths.floating.len(),
                            if winner == 2 { 3 } else { 2 },
                            "{detail}"
                        );
                        let edge = list(&after["links"]).last().unwrap();
                        assert_eq!(edge[1], if left || winner == 5 { 2 } else { 1 }, "{detail}");
                        assert_eq!(
                            edge[3],
                            if winner == 6 {
                                9
                            } else if left {
                                5
                            } else {
                                8
                            },
                            "{detail}"
                        );
                    }
                    a.history(false);
                    assert!(a.doc == doc, "{detail}");
                    a.history(true);
                    assert!(a.doc == after, "{detail}");
                }
                cases.push(json!({"before":doc,"after":after,"mode":mode,"zoom":z}));
            }
        }
    }
    if std::env::var("BETTER_CUI_STACK_EXPORT").as_deref() == Ok("1") {
        std::fs::write("target/stackroute-cases.json", serde_json::to_vec(&cases)?)?;
    }
    println!(
        "stacked_rust cases={} blocked={unchanged} undo=match redo=match submitted=0",
        cases.len()
    );
    Ok(())
}

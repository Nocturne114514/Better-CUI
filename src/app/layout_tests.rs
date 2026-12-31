//! 验证选区排列只改变一个轴。对照数据只来自合成案例，用户工作流
//! 只在内存中检查，永远不写回文件，也不会把其中的节点值传给浏览器。
use super::tests::{gesture, text_control, tick};
use super::*;
use crate::layout::Placement::{self, *};
use egui::{Context, Event as Input, Modifiers, PointerButton};

/// 不比较文本化 JSON。数字表示、对象型坐标、扩展数据和隔壁图都应原样保留。
fn check_move(a: &mut App, op: Placement, anchor: Option<usize>) -> Result<bool> {
    let original = a.doc.clone();
    let selected = a.canvas.selected.clone();
    let prior = a.undo.len();
    let axis = usize::from(matches!(op, Top | Bottom | Vertical | MoveY(_)));
    a.action(Action::Place(op, anchor))?;
    assert_eq!(a.canvas.selected, selected);
    if original == a.doc {
        assert_eq!(prior, a.undo.len());
        return Ok(false);
    }
    let after = a.doc.clone();
    let mut restored = after.clone();
    for &idx in &selected {
        let prev = &graph(&original, a.sub)["nodes"][idx]["pos"];
        let next = &mut graph_mut(&mut restored, a.sub)["nodes"][idx]["pos"];
        if prev.is_object() {
            let field = ["0", "1"][axis];
            next[field] = prev[field].clone();
        } else {
            next[axis] = prev[axis].clone();
        }
    }
    assert!(restored == original, "其它字段被改写");
    a.history(false);
    assert!(a.doc == original && a.canvas.selected == selected);
    a.history(true);
    assert!(a.doc == after && a.canvas.selected == selected);
    Ok(true)
}

#[test]
fn layout_precision_legacy_undo_and_rejection() -> Result<()> {
    let mut d = parse(crate::SAMPLE)?;
    d["nodes"][0]["pos"] = json!({"0":-50.125,"1":2.012345678901234,"extension":41});
    d["nodes"][0]["flags"]["pinned"] = json!(true);
    d["nodes"][1]["pos"] = json!([5.25, 217, "preserve"]);
    d["nodes"][1]["size"] = json!({"0":330,"1":145});
    d["nodes"][1]["flags"]["collapsed"] = json!(true);
    let mut a = App::new(d.clone(), None, String::new());
    a.canvas.selected = vec![1, 3, 0];
    a.canvas.points.insert(42);
    a.action(Action::Place(Right, Some(3)))?;
    assert!(a.canvas.points.contains(&42));
    assert_eq!(a.doc["nodes"][0]["pos"]["0"], 317.);
    assert_eq!(a.doc["nodes"][0]["pos"]["1"], d["nodes"][0]["pos"]["1"]);
    assert_eq!(a.doc["nodes"][0]["pos"]["extension"], 41);
    assert_eq!(a.doc["nodes"][1]["pos"], json!([217., 217, "preserve"]));
    assert_eq!(a.undo.len(), 1);
    a.action(Action::Place(Right, Some(3)))?;
    assert_eq!(a.undo.len(), 1);
    a.history(false);
    assert_eq!(a.doc, d);
    a.canvas.selected = vec![4, 5];
    a.action(Action::Place(Top, None))?;
    assert_eq!(a.redo.len(), 1);
    for (ids, anchor) in [
        (vec![1, 1], None),
        (vec![2, 99], None),
        (vec![0, 1], Some(5)),
    ] {
        a.canvas.selected = ids;
        assert!(a.action(Action::Place(Left, anchor)).is_err());
        assert!(a.doc == d && a.undo.is_empty() && a.redo.len() == 1);
    }
    a.canvas.selected = vec![0, 1, 3];
    a.doc["nodes"][3]["pos"][0] = json!(99999984);
    a.doc["nodes"][3]["size"][0] = json!(1000);
    let before = a.doc.clone();
    assert!(a.action(Action::Place(Right, None)).is_err());
    assert!(a.doc == before && a.undo.is_empty());
    Ok(())
}

#[test]
fn layout_subgraph_scope_and_fractional_gaps() -> Result<()> {
    let d = parse(include_str!("../../examples/subgraph.json"))?;
    let mut a = App::new(d, None, String::new());
    a.navigate(Some(0));
    a.canvas.selected = vec![0, 1];
    assert!(check_move(&mut a, Bottom, Some(1))?);
    assert_eq!(a.g()["nodes"][0]["pos"][1], 201.);
    let mut a = App::new(parse(crate::SAMPLE)?, None, String::new());
    a.canvas.selected = vec![2, 1, 0, 3];
    a.doc["nodes"][3]["pos"][0] = json!(830);
    assert!(check_move(&mut a, Horizontal, None)?);
    assert_eq!(a.doc["nodes"][2]["pos"][0], 0);
    assert_eq!(a.doc["nodes"][1]["pos"][0], 830. / 3.);
    assert_eq!(a.doc["nodes"][0]["pos"][0], 1660. / 3.);
    assert!(!check_move(&mut a, Horizontal, None)?);
    Ok(())
}

pub(super) fn context(ctx: &Context, a: &mut App, pos: Pos2) {
    for pressed in [true, false] {
        tick(
            ctx,
            a,
            vec![
                Input::PointerMoved(pos),
                Input::PointerButton {
                    pos,
                    button: PointerButton::Secondary,
                    pressed,
                    modifiers: Modifiers::NONE,
                },
            ],
        );
    }
    for _ in 0..3 {
        tick(ctx, a, vec![]);
    }
}
pub(super) fn pick(ctx: &Context, a: &mut App, menu: &str, item: &str) {
    for label in [menu, item] {
        let p = text_control(ctx, a, label, 0.);
        gesture(ctx, a, p, p);
        for _ in 0..3 {
            tick(ctx, a, vec![]);
        }
    }
}

#[test]
fn layout_right_click_and_blank() -> Result<()> {
    for (target, menu, item, op, anchor) in [
        (Some(3), "对齐到此节点", "右对齐", Right, Some(3)),
        (None, "对齐选中节点", "底端对齐", Bottom, None),
        (Some(1), "均匀分布", "水平分布", Horizontal, None),
        (Some(0), "均匀分布", "垂直分布", Vertical, None),
    ] {
        let ctx = Context::default();
        let mut doc = parse(crate::SAMPLE)?;
        doc["nodes"][0]["flags"]["pinned"] = json!(true);
        let mut a = App::new(doc.clone(), None, String::new());
        for _ in 0..3 {
            tick(&ctx, &mut a, vec![]);
        }
        a.canvas.selected = vec![2, 1, 3, 0];
        let mut expected = doc.clone();
        op.plan(&doc, &a.canvas.selected, anchor)?
            .apply(&mut expected);
        assert!(doc != expected);
        let at = target.map_or(egui::pos2(82., 125.), |i: usize| {
            let r = a.geometry.as_ref().unwrap().rects[i];
            (r.center_top() + vec2(0., 14.)) * a.canvas.zoom + a.canvas.offset
        });
        context(&ctx, &mut a, at);
        assert_eq!(a.canvas.selected, vec![2, 1, 3, 0]);
        pick(&ctx, &mut a, menu, item);
        assert!(a.doc == expected, "{menu} {item} · {}", a.status);
        assert_eq!(a.undo.len(), 1);
        assert!(!egui::Popup::is_any_open(&ctx));
        a.history(false);
        assert!(a.doc == doc);
        assert_eq!(a.canvas.selected, vec![2, 1, 3, 0]);
    }
    println!("layout_click node=match blank=match distribute=both pinned=match undo=match");
    Ok(())
}

/// 浏览器提供原始选区顺序和画布。通过真实的动作分发并写入新文件，
/// 之后由原版单独重开、比较坐标和执行图，Rust 不读取期望位置。
#[test]
fn layout_browser_bridge() -> Result<()> {
    let Some(dir) = std::env::var_os("BETTER_CUI_LAYOUT_CASES") else {
        return Ok(());
    };
    let dir = PathBuf::from(dir);
    let cases: V = serde_json::from_slice(&std::fs::read(dir.join("input.json"))?)?;
    let mut result = vec![];
    for c in list(&cases) {
        let d = validate(c["doc"].clone())?;
        let mut a = App::new(d, None, String::new());
        let find = |id: &V| {
            list(&a.doc["nodes"])
                .iter()
                .position(|n| key(&n["id"]) == key(id))
                .context("节点不存在")
        };
        a.canvas.selected = list(&c["ids"])
            .iter()
            .map(find)
            .collect::<Result<Vec<_>>>()?;
        let anchor = (!c["anchor"].is_null())
            .then(|| find(&c["anchor"]))
            .transpose()?;
        let op = match text(&c["op"]) {
            "Top" => Top,
            "Bottom" => Bottom,
            "Left" => Left,
            "Right" => Right,
            "Horizontally" => Horizontal,
            "Vertically" => Vertical,
            "Up" => MoveY(-10),
            "Down" => MoveY(10),
            "NudgeLeft" => MoveX(-10),
            "NudgeRight" => MoveX(10),
            "Snap" => {
                a.checkpoint();
                a.action(Action::Snap(
                    crate::layout::grid::Target::Nodes,
                    c["step"].as_f64().unwrap() as f32,
                ))?;
                result.push(a.doc);
                continue;
            }
            _ => anyhow::bail!("未知命令"),
        };
        check_move(&mut a, op, anchor)?;
        verify_links(a.g())?;
        result.push(a.doc);
    }
    write_new_json(&dir.join("result.json"), &V::Array(result))?;
    Ok(())
}

/// 使用完整的按下、移动、Shift 变化与释放。吸附必须在最后的位移之后，
/// 不能把每一步都舍入，也不能用按下时的修饰键替代松手时的修饰键。
fn drag(ctx: &Context, a: &mut App, at: Pos2, delta: egui::Vec2, shift: bool) {
    for (phase, pos) in [at, at + delta, at + delta].into_iter().enumerate() {
        let mods = if shift && phase == 2 {
            Modifiers::SHIFT
        } else {
            Modifiers::NONE
        };
        let mut events = vec![Input::ModifiersChanged(mods), Input::PointerMoved(pos)];
        if phase != 1 {
            events.push(Input::PointerButton {
                pos,
                button: PointerButton::Primary,
                pressed: phase == 0,
                modifiers: mods,
            });
        }
        tick(ctx, a, events);
    }
    tick(ctx, a, vec![Input::ModifiersChanged(Modifiers::NONE)]);
}

#[test]
fn layout_grid_release_resize_and_nudge() -> Result<()> {
    let ctx = Context::default();
    let mut doc = parse(crate::SAMPLE)?;
    doc["nodes"][1]["flags"]["pinned"] = json!(true);
    let mut a = App::new(doc.clone(), None, String::new());
    a.canvas.fit = false;
    a.canvas.offset = vec2(80., 190.);
    a.canvas.zoom = 1.;
    for _ in 0..3 {
        tick(&ctx, &mut a, vec![]);
    }
    let at = egui::pos2(172., 177.);
    a.canvas.selected = vec![0, 1];
    drag(&ctx, &mut a, at, vec2(18., -14.), true);
    assert_eq!(pair(&a.doc["nodes"][0]["pos"]), [20., -10.]);
    assert_eq!(a.doc["nodes"][1], doc["nodes"][1]);
    assert_eq!(a.undo.len(), 1);
    a.history(false);
    assert_eq!(a.doc, doc);
    drag(&ctx, &mut a, at, vec2(18., -14.), false);
    assert_eq!(pair(&a.doc["nodes"][0]["pos"]), [18., -14.]);
    a.history(false);
    let resize = egui::pos2(308., 330.);
    drag(&ctx, &mut a, resize, vec2(37., 22.), true);
    assert_eq!(pair(&a.doc["nodes"][0]["size"]), [270., 160.]);
    a.history(false);
    assert_eq!(a.doc, doc);
    a.canvas.selected = vec![0, 1];
    context(&ctx, &mut a, at);
    pick(&ctx, &mut a, "网格与微移", "向右移动一格");
    assert_eq!(pair(&a.doc["nodes"][0]["pos"]), [10., 0.]);
    assert_eq!(pair(&a.doc["nodes"][1]["pos"]), [10., 217.]);
    a.history(false);
    assert_eq!(a.doc, doc);
    context(&ctx, &mut a, at);
    pick(&ctx, &mut a, "网格与微移", "拖动和缩放节点时自动吸附");
    assert_eq!(crate::layout::grid::Grid::active(&ctx, false), Some(10.));
    egui::Popup::close_all(&ctx);
    tick(&ctx, &mut a, vec![]);
    drag(&ctx, &mut a, at, vec2(18., -14.), false);
    assert_eq!(pair(&a.doc["nodes"][0]["pos"]), [20., -10.]);
    assert!(a.undo.len() == 1 && a.serial == 0);
    println!(
        "layout_grid release=match resize=match nudge=match automatic=match manual=free undo=match"
    );
    Ok(())
}

#[test]
fn layout_grid_group_routes_and_boundary() -> Result<()> {
    use crate::layout::grid::Target;
    let mut d = parse(include_str!("../../examples/reroutes.json"))?;
    d["groups"] = json!([{"bounding":[-15,-25,300,280]}]);
    let points = &mut d["extra"]["reroutes"];
    let id = points[0]["id"].as_u64().unwrap();
    points[0]["pos"] = json!([-15, -11]);
    let mut a = App::new(d.clone(), None, String::new());
    a.canvas.selected = vec![0, 1];
    a.canvas.points.insert(id);
    a.checkpoint();
    let members = crate::layout::groups::Members {
        frames: vec![0],
        nodes: std::mem::take(&mut a.canvas.selected),
        points: std::mem::take(&mut a.canvas.points),
    };
    a.action(Action::Snap(Target::Groups(members.into()), 10.))?;
    assert_eq!(pair(&a.g()["groups"][0]["bounding"]), [-10., -20.]);
    assert_eq!(pair(&a.g()["extra"]["reroutes"][0]["pos"]), [-10., -6.]);
    assert_eq!(pair(&a.g()["nodes"][1]["pos"]), [0., 220.]);
    verify_links(a.g())?;
    a.history(false);
    assert_eq!(a.doc, d);
    let mut a = App::new(
        parse(include_str!("../../examples/subgraph.json"))?,
        None,
        String::new(),
    );
    a.navigate(Some(0));
    a.edit()["outputNode"]["bounding"] = json!([7, -9, 172, 109]);
    a.action(Action::Snap(Target::Boundary("outputNode"), 12.))?;
    assert_eq!(
        a.g()["outputNode"]["bounding"],
        json!([12., -12., 172, 109])
    );
    Ok(())
}

/// 真实工作流中包含共享定义、固定节点、旧坐标和自定义扩展。
/// 比较每次动作前后的整个文档，除一个坐标外任何内容变化都视为失败。
#[test]
fn layout_local_graphs() -> Result<()> {
    let Some(dir) = std::env::var_os("BETTER_CUI_TEXT_WORKFLOWS") else {
        return Ok(());
    };
    let (mut files, mut graphs, mut nodes, mut edits, mut noop) = (0, 0, 0, 0, 0);
    for f in std::fs::read_dir(dir)? {
        let p = f?.path();
        if !p
            .extension()
            .is_some_and(|e| e.eq_ignore_ascii_case("json"))
        {
            continue;
        }
        let doc = load(&p)?;
        files += 1;
        for scope in std::iter::once(None).chain((0..subgraphs(&doc).len()).map(Some)) {
            let total = list(&graph(&doc, scope)["nodes"]).len();
            if total < 2 {
                continue;
            }
            graphs += 1;
            nodes += total;
            for op in [
                Left,
                Right,
                Top,
                Bottom,
                Horizontal,
                Vertical,
                MoveX(10),
                MoveY(-10),
            ] {
                let mut a = App::new(doc.clone(), None, String::new());
                a.navigate(scope);
                a.canvas.selected = (0..total).rev().collect();
                if check_move(&mut a, op, None)? {
                    edits += 1;
                } else {
                    noop += 1;
                }
                assert_eq!(a.serial, 0);
            }
        }
    }
    println!(
        "layout_local files={files} scopes={graphs} nodes={nodes} changed={edits} noop={noop} other_fields=unchanged undo=match redo=match submitted=0 written=0"
    );
    Ok(())
}

/// 原版实测按下位置、拖动中间值和序列化结果。用窗口同路径的指针事件，
/// 同时检查重新分配的文本框高度、接线点和撤销边界，避免只验证最终尺寸。
#[test]
fn node_resize_four_corners() -> Result<()> {
    let reference: V = serde_json::from_str(include_str!("../../scripts/compat/node_resize.json"))?;
    let source = parse(include_str!("../../examples/text-layout.json"))?;
    let mut steps = 0;
    for case in list(&reference["cases"]) {
        let mut n = source["nodes"][1].clone();
        n["inputs"][0]["link"] = V::Null;
        n["outputs"][0]["links"] = json!([]);
        n["pos"] = json!({"0":343,"1":277,"keep":17});
        n["size"] = json!({"0":360,"1":350,"keep":23});
        let original = json!({"version":0.4,"nodes":[n],"links":[]});
        let ctx = Context::default();
        let mut a = App::new(original.clone(), None, String::new());
        a.canvas.fit = false;
        let z = num(&case["scale"]);
        a.canvas.zoom = z;
        a.canvas.offset = vec2(60., 10.);
        for _ in 0..3 {
            tick(&ctx, &mut a, vec![]);
        }
        let corner = text(&case["corner"]);
        let start = egui::pos2(
            if corner.contains('W') { 347. } else { 699. },
            if corner.contains('N') { 251. } else { 623. },
        ) * z
            + a.canvas.offset;
        let mods = if case["mode"] == "grid" {
            Modifiers::SHIFT
        } else {
            Modifiers::NONE
        };
        let button = |pos, pressed| Input::PointerButton {
            pos,
            pressed,
            button: PointerButton::Primary,
            modifiers: mods,
        };
        tick(
            &ctx,
            &mut a,
            vec![
                Input::ModifiersChanged(mods),
                Input::PointerMoved(start),
                button(start, true),
            ],
        );
        let mut end = start;
        let check = |a: &App, expected: &V| {
            let node = &a.doc["nodes"][0];
            let [x, y] = pair(&node["pos"]);
            let [w, h] = pair(&node["size"]);
            let want = [
                num(&expected[0]),
                num(&expected[1]),
                num(&expected[2]),
                num(&expected[3]),
            ];
            assert_eq!([x, y, w, h], want, "{case}");
            assert_eq!(node["pos"]["keep"], 17);
            assert_eq!(node["size"]["keep"], 23);
            assert_eq!(a.undo.len(), 1);
        };
        for (i, travel) in list(&case["travel"]).iter().enumerate() {
            let [dx, dy] = pair(travel);
            end = start + vec2(dx, dy) * z;
            tick(&ctx, &mut a, vec![Input::PointerMoved(end)]);
            check(&a, &case["drag"][i]);
            steps += 1;
        }
        tick(&ctx, &mut a, vec![button(end, false)]);
        tick(&ctx, &mut a, vec![Input::ModifiersChanged(Modifiers::NONE)]);
        check(&a, &case["saved"]);
        let saved = serde_json::to_vec(&a.doc)?;
        let roundtrip: V = serde_json::from_slice(&saved)?;
        let geometry = crate::canvas::Geometry::new(&roundtrip, &V::Null, &[]);
        let [x, y] = pair(&roundtrip["nodes"][0]["pos"]);
        let [w, h] = pair(&roundtrip["nodes"][0]["size"]);
        assert_eq!(
            geometry.socket_position(0, true, 0),
            Some(egui::pos2(x + w - 9., y + 14.))
        );
        assert_eq!(
            geometry.socket_position(0, false, 1),
            Some(egui::pos2(x + 10., y + 36. + (h - 50.) * 0.5))
        );
        a.history(false);
        assert_eq!(a.doc, original);
        a.history(true);
        assert_eq!(a.doc, roundtrip);
    }
    assert_eq!(steps, 48);
    println!(
        "node_resize_four_corners gestures=36 moves={steps} save=match ports=match undo_redo=match"
    );
    Ok(())
}

/// 在每张本地画布选择最上层可见、未锁定的节点。文件只读，错误包含计数和
/// 阶段，不输出节点类型、文件名、模型名或文档差异。手势在画布中心发起。
#[test]
fn node_resize_local_graphs() -> Result<()> {
    let Some(dir) = std::env::var_os("BETTER_CUI_TEXT_WORKFLOWS") else {
        return Ok(());
    };
    let (mut graphs, mut resized) = (0, 0);
    for entry in std::fs::read_dir(dir)? {
        let path = entry?.path();
        if !path
            .extension()
            .is_some_and(|v| v.eq_ignore_ascii_case("json"))
        {
            continue;
        }
        let doc = load(&path)?;
        for scope in std::iter::once(None).chain((0..subgraphs(&doc).len()).map(Some)) {
            graphs += 1;
            let ctx = Context::default();
            let mut a = App::new(doc.clone(), None, String::new());
            a.navigate(scope);
            for _ in 0..3 {
                tick(&ctx, &mut a, vec![]);
            }
            let rects = &a.geometry.as_ref().unwrap().rects;
            let Some((idx, start)) =
                list(&a.g()["nodes"])
                    .iter()
                    .enumerate()
                    .rev()
                    .find_map(|(idx, n)| {
                        let start = rects[idx].max - vec2(3., 3.);
                        (!crate::canvas::pinned(n)
                            && n["flags"]["collapsed"] != true
                            && n["resizable"] != false
                            && n["type"] != "Reroute"
                            && !rects[idx + 1..].iter().any(|r| r.contains(start)))
                        .then_some((idx, start))
                    })
            else {
                continue;
            };
            let at = egui::pos2(510., 360.);
            a.canvas.zoom = 1.;
            a.canvas.offset = at - start;
            tick(&ctx, &mut a, vec![]);
            drag(&ctx, &mut a, at, vec2(43., 32.), false);
            let size = &a.g()["nodes"][idx]["size"];
            let mut expected = doc.clone();
            let prior = &mut graph_mut(&mut expected, scope)["nodes"][idx]["size"];
            ensure!(
                prior != size && a.undo.len() == 1,
                "画布 {graphs} 未调整指定节点"
            );
            *prior = size.clone();
            ensure!(
                a.doc == expected && a.serial == 0,
                "画布 {graphs} 有其他改动"
            );
            a.history(false);
            ensure!(a.doc == doc, "画布 {graphs} 撤销不符");
            a.history(true);
            ensure!(a.doc == expected, "画布 {graphs} 重做不符");
            resized += 1;
        }
    }
    println!(
        "node_resize_local graphs={graphs} resized={resized} other_fields=unchanged undo_redo=match submitted=0 written=0"
    );
    Ok(())
}

//! 逐段回放原版鼠标手势。区分按下前的修饰键与超过拖动阈值后的修饰键，
//! 同时检查成员坐标、UI 选区、撤销粒度和下一次键盘操作。
use super::tests::{gesture, tick};
use super::*;
use egui::{Context, Event as Input, Modifiers, PointerButton, pos2};

fn source(data: &V, modern: bool) -> V {
    let groups: Vec<_> = list(&data["groups"])
        .iter()
        .enumerate()
        .map(|(i, b)| json!({"id":i+1,"title":"Example","bounding":b,"flags":{"pinned":i==3}}))
        .collect();
    let nodes:Vec<_>=list(&data["nodes"]).iter().enumerate()
        .map(|(i,b)|json!({"id":i+1,"type":"StringConcatenate","pos":[b[0],b[1]],"size":[b[2],b[3]],"flags":{"pinned":i==1}})).collect();
    let points: Vec<_> = list(&data["points"])
        .iter()
        .enumerate()
        .map(|(i, p)| json!({"id":i+1,"pos":p,"linkIds":[]}))
        .collect();
    let mut doc = json!({"nodes":nodes,"groups":groups,"links":[]});
    if modern {
        doc["version"] = json!(1);
        doc["reroutes"] = json!(points);
    } else {
        doc["version"] = json!(0.4);
        doc["extra"] = json!({"reroutes":points});
    }
    doc
}

/// 只允许改位置。除了对照逐帧坐标，把位置还原后还必须与原文档完全相同。
fn verify_motion(a: &App, before: &V, expected: &V, name: &str, step: usize) {
    assert_eq!(
        a.canvas.group_selection(),
        (expected["groupOnly"] == true).then_some(0),
        "{name} selection step {step}"
    );
    let mut restored = a.doc.clone();
    for (table, field, key) in [
        ("groups", "bounding", "groups"),
        ("nodes", "pos", "nodes"),
        ("reroutes", "pos", "points"),
    ] {
        let (saved, current) = if table == "reroutes" && a.doc["version"] != 1 {
            (&before["extra"][table], &mut restored["extra"][table])
        } else {
            (&before[table], &mut restored[table])
        };
        assert_eq!(list(current).len(), list(&expected[key]).len());
        for (i, p) in list(&expected[key]).iter().enumerate() {
            assert_eq!(
                pair(&current[i][field]),
                pair(p),
                "{name} step {step} {table} {i}"
            );
            current[i][field][0] = saved[i][field][0].clone();
            current[i][field][1] = saved[i][field][1].clone();
        }
    }
    assert!(restored == *before, "{name} other fields changed");
}

#[test]
fn group_motion_original_pointer_steps() -> Result<()> {
    let fixture: V = serde_json::from_str(include_str!("../../scripts/compat/group_motion.json"))?;
    let mut frames = 0;
    let mut moved = 0;
    for modern in [false, true] {
        let doc = source(&fixture["source"], modern);
        for row in list(&fixture["cases"]) {
            let ctx = Context::default();
            let name = text(&row["name"]);
            let mut a = App::new(doc.clone(), None, String::new());
            a.canvas.fit = false;
            a.canvas.zoom = num(&row["scale"]);
            a.canvas.offset = vec2(60., 80.);
            for _ in 0..3 {
                tick(&ctx, &mut a, vec![]);
            }
            let start = pos2(280., 128.) * a.canvas.zoom + a.canvas.offset;
            let [dx, dy] = pair(&row["delta"]);
            let travel = vec2(dx, dy) * a.canvas.zoom;
            if row["selected"] == true {
                gesture(&ctx, &mut a, start, start);
                assert_eq!(a.canvas.group_selection(), Some(0));
            }
            let bits = row["ctrl"].as_u64().unwrap();
            let mods = |i: usize| {
                if bits & (1u64 << i) != 0 {
                    Modifiers::CTRL | Modifiers::COMMAND
                } else {
                    Modifiers::NONE
                }
            };
            let button = |pos, pressed, modifiers| Input::PointerButton {
                pos,
                pressed,
                modifiers,
                button: PointerButton::Primary,
            };
            tick(
                &ctx,
                &mut a,
                vec![
                    Input::ModifiersChanged(mods(0)),
                    Input::PointerMoved(start),
                    button(start, true, mods(0)),
                ],
            );
            assert_eq!(list(&row["frames"]).len(), 5);
            for i in 1..=5 {
                let pos = start + travel * (i.min(4) as f32);
                let events = if i < 5 {
                    vec![Input::ModifiersChanged(mods(i)), Input::PointerMoved(pos)]
                } else {
                    let mut m = mods(4);
                    m.shift = row["grid"] == true;
                    vec![Input::ModifiersChanged(m), button(pos, false, m)]
                };
                tick(&ctx, &mut a, events);
                verify_motion(&a, &doc, &row["frames"][i - 1], name, i);
                frames += 1;
            }
            assert_eq!(a.serial, 0);
            if bits & 1 != 0 {
                assert!(a.doc == doc && a.undo.is_empty());
                continue;
            }
            moved += 1;
            assert!(a.undo.len() == 1 && a.doc != doc);
            let after = a.doc.clone();
            // 真实快捷键应固定外框，绝不能切换内部节点的图钉。
            let key = Input::Key {
                key: Key::P,
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers: Modifiers::NONE,
            };
            tick(
                &ctx,
                &mut a,
                vec![Input::ModifiersChanged(Modifiers::NONE), key],
            );
            let mut pinned = after.clone();
            pinned["groups"][0]["flags"]["pinned"] = json!(true);
            assert!(a.doc == pinned, "{name} pin");
            a.history(false);
            assert!(a.doc == after);
            a.history(false);
            assert!(a.doc == doc);
            a.history(true);
            assert!(a.doc == after);
        }
    }
    assert_eq!((frames, moved), (110, 20));
    println!(
        "group_motion versions=2 cases=11 frames={frames} pin={moved} positions=match selection=match undo=match redo=match submitted=0"
    );
    Ok(())
}

/// 本机工作流只在内存副本上执行一次预选中的整组平移。按每个成员原坐标独立
/// 计算期望值，恢复位置后连同其他子图一起比较，避免批量移动意外修改执行参数。
#[test]
fn group_motion_local_workflows() -> Result<()> {
    use crate::canvas::pinned;
    use crate::layout::groups::{Motion, contains, group_rect, nested};
    let Some(dir) = std::env::var_os("BETTER_CUI_TEXT_WORKFLOWS") else {
        return Ok(());
    };
    let (mut files, mut graphs, mut groups, mut children, mut nodes, mut points) =
        (0, 0, 0, 0, 0, 0);
    let delta = vec2(23., -17.);
    for entry in std::fs::read_dir(dir)? {
        let path = entry?.path();
        if !path
            .extension()
            .is_some_and(|v| v.eq_ignore_ascii_case("json"))
        {
            continue;
        }
        let doc = load(&path)?;
        files += 1;
        for scope in std::iter::once(None).chain((0..subgraphs(&doc).len()).map(Some)) {
            graphs += 1;
            let original = graph(&doc, scope);
            let frames = list(&original["groups"]);
            if frames.is_empty() {
                continue;
            }
            let mut app = App::new(doc.clone(), None, String::new());
            app.navigate(scope);
            let ctx = Context::default();
            for _ in 0..3 {
                tick(&ctx, &mut app, vec![]);
            }
            let rects = app.geometry.as_ref().unwrap().rects.clone();
            for (index, group) in frames.iter().enumerate() {
                if pinned(group) || group["locked"] == true {
                    continue;
                }
                let area = group_rect(group)?;
                let mut motion = Motion::begin(app.g(), &rects, index, true).unwrap();
                let members = motion.step(app.g(), &rects, delta, false);
                app.action(Action::Checkpoint)?;
                app.action(Action::GroupMove(members, delta))?;
                let mut restored = app.doc.clone();
                let g = graph_mut(&mut restored, scope);
                let check = |old: &V, new: &mut V| {
                    let [x, y] = pair(old);
                    assert!(pair(new) == [x + delta.x, y + delta.y]);
                    *new = old.clone();
                };
                for (i, item) in frames.iter().enumerate() {
                    if i == index
                        || (!pinned(item) && item["locked"] != true && nested(area, item).is_some())
                    {
                        let b = &mut g["groups"][i]["bounding"];
                        assert!(list(b)[2..] == list(&item["bounding"])[2..]);
                        check(&item["bounding"], b);
                        children += usize::from(i != index);
                    }
                }
                for (i, rect) in rects.iter().enumerate() {
                    let node = &original["nodes"][i];
                    if !pinned(node) && contains(area, rect.center()) {
                        check(&node["pos"], &mut g["nodes"][i]["pos"]);
                        nodes += 1;
                    }
                }
                let root = list(&original["links"])
                    .first()
                    .map_or(num(&original["version"]) >= 1., V::is_object);
                for (i, p) in crate::routes::geometry_points(original).iter().enumerate() {
                    if contains(area, pair(&p["pos"]).into()) && p["id"].is_u64() {
                        let table = if root { &mut *g } else { &mut g["extra"] };
                        check(&p["pos"], &mut table["reroutes"][i]["pos"]);
                        points += 1;
                    }
                }
                assert!(restored == doc && app.undo.len() == 1 && app.serial == 0);
                let after = app.doc.clone();
                app.history(false);
                assert!(app.doc == doc);
                app.history(true);
                assert!(app.doc == after);
                app.history(false);
                groups += 1;
            }
        }
    }
    println!(
        "group_motion_local files={files} graphs={graphs} groups={groups} nested_moves={children} node_moves={nodes} point_moves={points} undo=match redo=match submitted=0"
    );
    Ok(())
}

//! 覆盖原版命令的混合状态、真实右键入口和当前子图的原子撤销。
//! 用户文件只在内存里回放，永不写回，也不发给比较用浏览器。
use super::layout_tests::context;
use super::tests::{gesture, text_control, tick};
use super::*;
use crate::layout::grid::Grid;
use egui::{Context, pos2};

const FIXTURE: &str = include_str!("../../scripts/compat/fit_layout.json");

#[test]
fn fit_layout_mixed_nodes() -> Result<()> {
    let cases: V = serde_json::from_str(FIXTURE)?;
    let mut original = json!({"nodes":cases["compact"],"links":[],"groups":[]});
    original["nodes"][0]["size"] = json!({"0":420,"1":360,"extra":"keep"});
    original["nodes"][1]["size"] = json!([420,360,{"other":2}]);
    let mut a = App::new(original.clone(), None, String::new());
    let total = list(&cases["sizes"]).len();
    a.canvas.selected = (0..total).rev().collect();
    a.canvas.selected.push(total + 7);
    assert!(a.action(Action::FitNodes).is_err());
    assert!(a.doc == original && a.undo.is_empty());
    a.canvas.selected.pop();
    a.action(Action::FitNodes)?;
    let mut restored = a.doc.clone();
    for (i, expected) in list(&cases["sizes"]).iter().enumerate() {
        assert_eq!(
            pair(&a.g()["nodes"][i]["size"]),
            pair(expected),
            "mixed node {i}"
        );
        restored["nodes"][i]["size"] = original["nodes"][i]["size"].clone();
    }
    assert_eq!(a.doc["nodes"][0]["size"]["extra"], "keep");
    assert_eq!(a.doc["nodes"][1]["size"][2]["other"], 2);
    assert!(restored == original);
    let after = a.doc.clone();
    a.action(Action::FitNodes)?;
    assert!(a.doc == after && a.undo.len() == 1);
    a.history(false);
    assert!(a.doc == original && a.canvas.selected.len() == total);
    a.history(true);
    assert!(a.doc == after);
    println!("fit_mixed nodes={total} undo=match redo=match repeated=noop");
    Ok(())
}

#[test]
fn fit_layout_original_groups() -> Result<()> {
    let cases: V = serde_json::from_str(FIXTURE)?;
    let mut count = 0;
    for row in list(&cases["cases"]) {
        let name = text(&row["name"]);
        let source = &row["source"];
        let initial = json!({"version":1,"state":{"lastGroupId":13},"nodes":source["nodes"],
            "groups":source["groups"],"reroutes":source["points"],"links":[]});
        let mut a = App::new(initial.clone(), None, String::new());
        let grid = Grid::fixture(
            row["padding"].as_u64().unwrap() as u8,
            row["grid"].as_u64().map(|v| v as u16),
        );
        let create = name.starts_with("new");
        if create {
            match name {
                "new-group" => {
                    let ctx = Context::default();
                    for _ in 0..3 {
                        tick(&ctx, &mut a, vec![]);
                    }
                    let at = pos2(125., 80.) * a.canvas.zoom + a.canvas.offset;
                    context(&ctx, &mut a, at);
                    assert_eq!(a.canvas.group_selection(), Some(0));
                }
                "new-point" => {
                    a.canvas.points.insert(row["selected"][0].as_u64().unwrap());
                }
                _ => a.canvas.selected = vec![0, 1],
            }
            a.action(Action::GroupNew(grid))?;
        } else {
            a.action(Action::FitGroup(0, grid))?;
        }
        let i = if create {
            list(&initial["groups"]).len()
        } else {
            0
        };
        let actual = &a.g()["groups"][i]["bounding"];
        let read = |v: &V| list(v).iter().map(num).collect::<Vec<_>>();
        assert_eq!(read(actual), read(&row["result"]), "{name}");
        let mut expected = initial.clone();
        if create {
            assert_eq!(a.g()["groups"][i]["id"], 14);
            expected["state"]["lastGroupId"] = json!(14);
            expected["groups"]
                .as_array_mut()
                .unwrap()
                .push(a.g()["groups"][i].clone());
        } else {
            expected["groups"][i]["bounding"] = actual.clone();
        }
        assert!(a.doc == expected, "{name}");
        if name == "empty" {
            assert!(a.undo.is_empty())
        } else {
            assert_eq!(a.undo.len(), 1, "{name}");
            a.history(false);
            assert!(a.doc == initial, "{name}");
            a.history(true);
            assert!(a.doc == expected, "{name}");
        }
        count += 1;
    }
    assert_eq!(count, 15);
    println!("fit_groups source=original cases={count} members=match bounds=match");
    Ok(())
}

#[test]
fn fit_layout_menu_and_history() -> Result<()> {
    for node in [true, false] {
        let ctx = Context::default();
        let original = parse(include_str!("../../examples/colors.json"))?;
        let mut a = App::new(original.clone(), None, String::new());
        for _ in 0..3 {
            tick(&ctx, &mut a, vec![]);
        }
        let (at, label) = if node {
            a.canvas.selected = vec![1, 0];
            (pos2(84., -15.), "按内容调整节点尺寸")
        } else {
            (pos2(40., -80.), "分组贴合内容")
        };
        let at = at * a.canvas.zoom + a.canvas.offset;
        context(&ctx, &mut a, at);
        let p = text_control(&ctx, &mut a, label, 0.);
        gesture(&ctx, &mut a, p, p);
        for _ in 0..3 {
            tick(&ctx, &mut a, vec![]);
        }
        assert!(!egui::Popup::is_any_open(&ctx));
        assert!(a.doc != original && a.undo.len() == 1, "{label}");
        assert_eq!(a.doc["groups"] == original["groups"], node);
        assert_eq!(a.doc["nodes"] != original["nodes"], node);
        assert_eq!(a.serial, 0);
        a.history(false);
        assert!(a.doc == original);
    }
    println!("fit_menu nodes=match group=match undo=match submitted=0");
    Ok(())
}

#[test]
fn fit_layout_local_workflows() -> Result<()> {
    let Some(dir) = std::env::var_os("BETTER_CUI_TEXT_WORKFLOWS") else {
        return Ok(());
    };
    let (mut files, mut graphs, mut nodes, mut groups, mut changed, mut adjusted) =
        (0, 0, 0, 0, 0, 0);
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
            let mut a = App::new(doc.clone(), None, String::new());
            a.navigate(scope);
            let ctx = Context::default();
            for _ in 0..3 {
                tick(&ctx, &mut a, vec![]);
            }
            graphs += 1;
            let n = list(&a.g()["nodes"]).len();
            nodes += n;
            a.canvas.selected = (0..n).collect();
            a.action(Action::FitNodes)?;
            let after = a.doc.clone();
            let mut restored = after.clone();
            for i in 0..n {
                let next = &mut graph_mut(&mut restored, scope)["nodes"][i];
                let prev = &graph(&doc, scope)["nodes"][i];
                if next["size"] != prev["size"] {
                    changed += 1;
                    if let Some(size) = prev.get("size") {
                        next["size"] = size.clone();
                    } else {
                        next.as_object_mut().unwrap().shift_remove("size");
                    }
                }
            }
            assert!(restored == doc);
            if doc != after {
                a.history(false);
                assert!(a.doc == doc);
                a.history(true);
                assert!(a.doc == after);
                a.history(false);
            }
            for i in 0..list(&a.g()["groups"]).len() {
                groups += 1;
                tick(&ctx, &mut a, vec![]);
                a.action(Action::FitGroup(i, Grid::default()))?;
                if a.doc != doc {
                    adjusted += 1;
                    let mut restored = a.doc.clone();
                    graph_mut(&mut restored, scope)["groups"][i]["bounding"] =
                        graph(&doc, scope)["groups"][i]["bounding"].clone();
                    assert!(restored == doc);
                    a.history(false);
                    assert!(a.doc == doc);
                }
            }
            assert_eq!(a.serial, 0);
        }
    }
    println!(
        "fit_local files={files} graphs={graphs} nodes={nodes} resized={changed} groups={groups} adjusted={adjusted} submitted=0"
    );
    Ok(())
}

/// 原版浏览器用四段指针位移记录拖动中与松手后的结果。子框内的节点应只移动一次，
/// 固定节点、固定子框和跨过组边缘但中心仍在外面的节点都应留在原处。
#[test]
fn fit_layout_nested_group_drag() -> Result<()> {
    use egui::{Event, Modifiers, PointerButton};
    let cases: V = serde_json::from_str(FIXTURE)?;
    let rows = list(&cases["drags"]);
    assert_eq!(rows.len(), 2);
    for row in rows {
        let before = &row["before"];
        let groups: Vec<_> = list(&before["groups"])
            .iter()
            .enumerate()
            .map(|(i, b)| json!({"id":i+1,"title":"Example","bounding":b,"flags":{"pinned":i==3}}))
            .collect();
        let nodes: Vec<_> = list(&before["nodes"]).iter().enumerate()
            .map(|(i, b)| json!({"id":i+1,"type":"StringConcatenate","pos":[b[0],b[1]],"size":[b[2],b[3]],"flags":{"pinned":i==1}}))
            .collect();
        let doc = json!({"nodes":nodes,"groups":groups,"links":[]});
        let ctx = Context::default();
        let mut a = App::new(doc.clone(), None, String::new());
        a.canvas.fit = false;
        a.canvas.zoom = 1.;
        a.canvas.offset = vec2(60., 65.);
        for _ in 0..3 {
            tick(&ctx, &mut a, vec![]);
        }
        let start = pos2(281., 128.) + a.canvas.offset;
        let button = |pos, pressed, modifiers| Event::PointerButton {
            pos,
            button: PointerButton::Primary,
            pressed,
            modifiers,
        };
        tick(
            &ctx,
            &mut a,
            vec![
                Event::PointerMoved(start),
                button(start, true, Modifiers::NONE),
            ],
        );
        let mods = if row["grid"] == true {
            Modifiers::SHIFT
        } else {
            Modifiers::NONE
        };
        let mut at = start;
        for _ in 0..4 {
            at += vec2(9., 6.);
            tick(
                &ctx,
                &mut a,
                vec![Event::ModifiersChanged(mods), Event::PointerMoved(at)],
            );
        }
        let verify = |a: &App, stage: &str| {
            let expected = &row[stage];
            for (i, b) in list(&expected["groups"]).iter().enumerate() {
                let actual = &a.g()["groups"][i]["bounding"];
                assert_eq!(pair(actual), pair(b), "{stage} group {i}");
                assert_eq!(actual[2], b[2]);
                assert_eq!(actual[3], b[3]);
            }
            for (i, b) in list(&expected["nodes"]).iter().enumerate() {
                let actual = &a.g()["nodes"][i];
                assert_eq!(pair(&actual["pos"]), pair(b), "{stage} node {i}");
                assert_eq!(actual["size"], doc["nodes"][i]["size"]);
            }
        };
        verify(&a, "mid");
        tick(
            &ctx,
            &mut a,
            vec![Event::ModifiersChanged(mods), button(at, false, mods)],
        );
        verify(&a, "after");
        assert!(a.undo.len() == 1 && a.serial == 0);
        let after = a.doc.clone();
        a.history(false);
        assert!(a.doc == doc);
        a.history(true);
        assert!(a.doc == after);
    }
    println!(
        "fit_nested original_drags=2 frames=6 nodes=5 motion=match release=match undo=match redo=match submitted=0"
    );
    Ok(())
}

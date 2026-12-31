//! 与 scripts/compat/clone.py 使用同一组画布坐标。测试从指针按下开始，
//! 不经过系统剪贴板，避免跨程序数据或用户工作流出现在浏览器中。
use super::*;

fn frame(ctx: &Context, a: &mut App, modifiers: Modifiers, events: Vec<Input>) {
    let mut all = vec![Input::ModifiersChanged(modifiers)];
    all.extend(events);
    tick(ctx, a, all);
}

fn button(pos: Pos2, pressed: bool, modifiers: Modifiers) -> Input {
    Input::PointerButton {
        pos,
        button: PointerButton::Primary,
        pressed,
        modifiers,
    }
}

/// 让副本在五个不同帧移动。首帧就应选中副本，最后一帧移动不能漏算。
fn replay(mode: &str) -> Result<V> {
    let sample = match mode {
        "graph" => include_str!("../../examples/routed-subgraph.json"),
        "floating" => include_str!("../../examples/floating.json"),
        _ => crate::SAMPLE,
    };
    let mut doc = parse(sample)?;
    if mode == "pin" {
        doc["nodes"][0]["flags"]["pinned"] = json!(true);
    }
    let ctx = Context::default();
    let mut a = App::new(doc.clone(), None, String::new());
    a.canvas.offset = vec2(200., 240.);
    a.canvas.zoom = if mode == "zoom" { 0.5 } else { 1. };
    a.canvas.fit = false;
    if mode == "select" {
        a.canvas.selected = vec![0, 1, 2];
    }
    for _ in 0..3 {
        tick(&ctx, &mut a, vec![]);
    }
    let start = if mode == "graph" {
        pos2(754., 515.)
    } else {
        point(&a, 75., -15.)
    };
    let mods = if mode == "ctrl" {
        Modifiers::ALT | Modifiers::CTRL | Modifiers::COMMAND
    } else {
        Modifiers::ALT
    };
    let count = list(&doc["nodes"]).len();
    frame(
        &ctx,
        &mut a,
        mods,
        vec![Input::PointerMoved(start), button(start, true, mods)],
    );
    let duplicate = mode != "ctrl";
    if duplicate {
        assert_eq!(a.canvas.selected, [count], "{mode} {}", a.status);
    }
    let held = if mode == "early" {
        Modifiers::NONE
    } else {
        mods
    };
    let mut end = start;
    if mode != "click" {
        for i in 1..=5 {
            end = start + vec2(9., 6.) * i as f32;
            frame(&ctx, &mut a, held, vec![Input::PointerMoved(end)]);
        }
    }
    frame(&ctx, &mut a, held, vec![button(end, false, held)]);
    tick(&ctx, &mut a, vec![]);
    let after = a.doc.clone();
    assert_eq!(list(&after["nodes"]).len(), count + usize::from(duplicate));
    assert_eq!(after["links"], doc["links"]);
    verify_links(&after)?;
    if duplicate {
        assert_eq!(&list(&after["nodes"])[..count], list(&doc["nodes"]));
        let n = &after["nodes"][count];
        assert_eq!(a.canvas.selected, [count]);
        let expected = match mode {
            "pin" | "click" => [5., 5.],
            "graph" => [529., 325.5],
            "zoom" => [95., 65.],
            _ => [50., 35.],
        };
        assert_eq!(pair(&n["pos"]), expected, "{mode}");
        assert!(list(&n["inputs"]).iter().all(|p| p["link"].is_null()));
        assert!(
            list(&n["outputs"])
                .iter()
                .all(|p| list(&p["links"]).is_empty())
        );
        if mode == "graph" {
            assert_ne!(n["type"], doc["nodes"][4]["type"]);
            assert_eq!(subgraphs(&after).len(), 2);
            verify_links(&subgraphs(&after)[1])?;
        } else {
            assert_eq!(n["widgets_values"], doc["nodes"][0]["widgets_values"]);
            assert_eq!(crate::canvas::pinned(n), mode == "pin");
        }
        if mode == "floating" {
            assert_eq!(after["floatingLinks"], doc["floatingLinks"]);
            assert_eq!(after["reroutes"], doc["reroutes"]);
            crate::routes::Routes::read(&after)?;
        }
    } else {
        assert_eq!(pair(&after["nodes"][0]["pos"]), [45., 30.]);
    }
    assert_eq!(a.undo.len(), 1);
    a.history(false);
    assert_eq!(a.doc, doc);
    a.history(true);
    assert_eq!(a.doc, after);
    Ok(after)
}

#[test]
fn alt_clone_pointer_matrix() -> Result<()> {
    for mode in [
        "drag", "click", "select", "pin", "early", "ctrl", "graph", "floating", "zoom",
    ] {
        let doc = replay(mode)?;
        if let Some(dir) = std::env::var_os("BETTER_CUI_CLONE_CASES") {
            save(&doc, &PathBuf::from(dir).join(format!("{mode}.json")))?;
        }
    }
    Ok(())
}

#[test]
fn alt_clone_failure_does_not_move_original() -> Result<()> {
    let (ctx, mut a) = setup();
    a.canvas.selected = vec![1];
    // 损坏的子图目录不能产生一半副本，按下后继续移动也不能拖走原选区。
    a.doc["definitions"] = json!({"subgraphs":[{"id":"broken"},{"id":"broken"}]});
    let before = a.doc.clone();
    let p = point(&a, 75., -15.);
    let q = p + vec2(90., 60.);
    frame(
        &ctx,
        &mut a,
        Modifiers::ALT,
        vec![Input::PointerMoved(p), button(p, true, Modifiers::ALT)],
    );
    tick(&ctx, &mut a, vec![Input::PointerMoved(q)]);
    tick(&ctx, &mut a, vec![button(q, false, Modifiers::NONE)]);
    assert_eq!(a.canvas.selected, [1]);
    assert!(a.undo.is_empty());
    assert_eq!(a.doc, before);
    Ok(())
}

#[test]
fn alt_clone_single_node_excludes_group() -> Result<()> {
    let doc = json!({"last_node_id":1,"nodes":[{"id":1,"type":"Note","pos":[25,60],"widgets_values":["保留正文"]}],"groups":[{"id":1,"bounding":[0,0,250,300]}],"links":[]});
    let (after, index) = crate::clipboard::clone_node(&doc, None, 0, &V::Null, vec2(0., 0.))?;
    assert_eq!(after["groups"], doc["groups"]);
    assert_eq!(pair(&after["nodes"][index]["pos"]), [30., 65.]);
    Ok(())
}

/// 在本机每张非空画布上复制一个节点，优先覆盖真实的嵌套实例。
/// 只在内存中复制和撤销，不进入合成样例导出路径，不读取模型或提交后端。
#[test]
fn alt_clone_local_workflows() -> Result<()> {
    let Some(folder) = std::env::var_os("BETTER_CUI_TEXT_WORKFLOWS") else {
        return Ok(());
    };
    let (mut files, mut scopes, mut instances) = (0, 0, 0);
    for entry in std::fs::read_dir(folder)? {
        let path = entry?.path();
        if !path
            .extension()
            .is_some_and(|s| s.eq_ignore_ascii_case("json"))
        {
            continue;
        }
        let doc = load(&path)?;
        files += 1;
        let mut a = App::new(doc.clone(), None, String::new());
        for sub in std::iter::once(None).chain((0..subgraphs(&doc).len()).map(Some)) {
            a.navigate(sub);
            let before = a.doc.clone();
            let nodes = list(&graph(&before, sub)["nodes"]);
            if nodes.is_empty() {
                continue;
            }
            let host = nodes
                .iter()
                .position(|n| subgraphs(&before).iter().any(|g| n["type"] == g["id"]));
            let idx = host.unwrap_or(0);
            a.action(Action::CloneNode(idx, vec2(20., 10.)))?;
            let result = list(&graph(&a.doc, sub)["nodes"]);
            ensure!(
                result.len() == nodes.len() + 1 && &result[..nodes.len()] == nodes,
                "原节点发生变化"
            );
            ensure!(
                graph(&before, sub)["links"] == graph(&a.doc, sub)["links"],
                "原图连线发生变化"
            );
            if host.is_some() {
                ensure!(
                    result[nodes.len()]["type"] != nodes[idx]["type"],
                    "未分离共享定义"
                );
                instances += 1;
            }
            a.history(false);
            ensure!(a.doc == before, "复制后未能还原工作流");
            scopes += 1;
        }
        ensure!(load(&path)? == doc, "原件已变化");
    }
    println!("alt_clone_local files={files} scopes={scopes} instances={instances} submitted=0");
    Ok(())
}

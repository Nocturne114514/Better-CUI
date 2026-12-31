//! 合成工作流覆盖同号节点、提升参数、旧格式、跨图事务和真实鼠标操作。
use super::*;
use crate::app::tests::{gesture, text_control, tick};
use egui::Context;

fn sample() -> Result<App> {
    Ok(App::new(
        parse(include_str!(
            "../../../../examples/parameter-favorites.json"
        ))?,
        None,
        String::new(),
    ))
}

fn open(a: &mut App) -> Context {
    let ctx = Context::default();
    a.inspect_favorites();
    for _ in 0..3 {
        tick(&ctx, a, vec![]);
    }
    ctx
}

#[test]
fn favorite_escaped_and_legacy_ids() -> Result<()> {
    let mut a = sample()?;
    let def = text(&subgraphs(&a.doc)[0]["id"]);
    assert_eq!(
        locator(None, &json!("a:b %中")).unwrap(),
        "~root:a%3Ab%20%25%E4%B8%AD"
    );
    assert_eq!(
        locator(Some(def), &json!("a:b")).unwrap(),
        format!("~subgraph:{def}:a%3Ab")
    );
    assert!(locator(Some("bad"), &json!(6)).is_none());
    let rows = &mut a.doc["extra"]["favoritedWidgets"]["favorites"];
    rows[0] = json!({"nodeId":1,"widgetName":"width","plugin":{"keep":true}});
    rows.as_array_mut()
        .unwrap()
        .push(json!({"nodeLocatorId":"999","widgetName":"missing"}));
    let before = a.doc.clone();
    let ctx = open(&mut a);
    assert_eq!(a.sections.groups, 4);
    assert_eq!(a.doc, before);
    a.filter_parameters("纯色底图".into());
    tick(&ctx, &mut a, vec![]);
    assert_eq!(a.sections.groups, 0);
    a.filter_parameters("height".into());
    tick(&ctx, &mut a, vec![]);
    assert_eq!(a.sections.groups, 2);
    a.change_favorite(Change::Move(0, 2))?;
    assert_eq!(entries(&a.doc)[2], entries(&before)[0]);
    assert_eq!(entries(&a.doc)[4], entries(&before)[4]);
    a.toggle_favorite(0, "width");
    assert_eq!(entries(&a.doc).len(), 4);
    a.history(false);
    a.history(false);
    assert_eq!(a.doc, before);
    Ok(())
}

#[test]
fn favorite_invalid_container_is_read_only() -> Result<()> {
    let mut a = sample()?;
    a.doc["extra"]["favoritedWidgets"]["favorites"] = json!({"future":1});
    let old = a.doc.clone();
    a.toggle_favorite(0, "width");
    assert_eq!(a.doc, old);
    assert!(a.undo.is_empty());
    assert!(a.status.contains("格式异常"));
    Ok(())
}

fn edit_and_sort(a: &mut App) -> Result<()> {
    let ctx = open(a);
    let list = a.sections.cache.as_ref().unwrap();
    assert_eq!(list.len(), 4);
    let g = &list[1];
    assert_eq!(g.scope, Some(0));
    assert_eq!(g.fields[g.slots[0]], "height");
    // 真正点击子图高度的数字框并全选输入，覆盖从界面到事务的整条路径。
    let point = text_control(&ctx, a, "256", 1100.);
    gesture(&ctx, a, point, point);
    for pressed in [true, false] {
        tick(
            &ctx,
            a,
            vec![egui::Event::Key {
                key: Key::A,
                physical_key: None,
                pressed,
                repeat: false,
                modifiers: egui::Modifiers::COMMAND,
            }],
        );
    }
    tick(&ctx, a, vec![egui::Event::Text("384".into())]);
    assert_eq!(subgraphs(&a.doc)[0]["nodes"][1]["widgets_values"][2], 384);
    assert_eq!(a.sub, None);
    a.change_favorite(Change::Move(3, 0))?;
    a.toggle_favorite(0, "height");
    a.toggle_favorite(0, "batch_size");
    tick(&ctx, a, vec![]);
    assert_eq!(a.sections.groups, 4);
    assert_eq!(a.doc["nodes"][0]["widgets_values"][1], 320);
    assert_eq!(a.serial, 0);
    Ok(())
}

#[test]
fn favorite_edit_same_id_in_two_scopes() -> Result<()> {
    let mut a = sample()?;
    let mut twin = a.doc["nodes"][0].clone();
    twin["id"] = json!(6);
    a.doc["nodes"].as_array_mut().unwrap().push(twin.clone());
    let before = a.doc.clone();
    edit_and_sort(&mut a)?;
    assert_eq!(a.doc["nodes"][4], twin);
    assert_eq!(subgraphs(&a.doc)[0]["nodes"][1]["widgets_values"][2], 384);
    for _ in 0..4 {
        a.history(false);
    }
    assert_eq!(a.doc, before);
    Ok(())
}

#[test]
fn favorite_drag_locate_remove() -> Result<()> {
    let mut a = sample()?;
    let ctx = open(&mut a);
    let before = a.doc.clone();
    let first = text_control(&ctx, &mut a, "#1 ", 1100.);
    let second = text_control(&ctx, &mut a, "#6 ", 1100.);
    gesture(&ctx, &mut a, second, first);
    assert_eq!(
        entries(&a.doc)[0],
        entries(&before)[1],
        "from {second:?} to {first:?}, history {}",
        a.undo.len()
    );
    for label in ["定位", "移除"] {
        let p = text_control(&ctx, &mut a, label, 1100.);
        gesture(&ctx, &mut a, p, p);
    }
    assert_eq!(a.sub, Some(0));
    assert_eq!(a.canvas.selected, [1]);
    assert_eq!(entries(&a.doc).len(), 3);
    assert_eq!(a.undo.len(), 2);
    Ok(())
}

#[test]
fn favorite_star_on_selected_and_all() -> Result<()> {
    let mut a = sample()?;
    let ctx = Context::default();
    a.inspect_node("1")?;
    for _ in 0..3 {
        tick(&ctx, &mut a, vec![]);
    }
    let before = a.doc.clone();
    for expected in [3, 4] {
        if expected == 4 {
            a.inspect_all();
            // 搜索框不能同时包含完整名称，否则文字定位会命中搜索词。
            a.filter_parameters("wid".into());
            tick(&ctx, &mut a, vec![]);
        }
        // 默认测试字体下 width 左侧是 8 点间隔和 16 点星标。
        let star = text_control(&ctx, &mut a, "width", 1100.) - vec2(30., 0.);
        gesture(&ctx, &mut a, star, star);
        assert_eq!(entries(&a.doc).len(), expected, "star at {star:?}");
    }
    assert_eq!(entries(&a.doc).last(), entries(&before).first());
    Ok(())
}

/// 脚本创建独立临时目录并用全新 Edge 页面读取结果。禁止覆盖已有输出。
#[test]
#[ignore = "由 scripts/compat/parameter_favorites.py 调用"]
fn favorite_browser_bridge() -> Result<()> {
    let dir = PathBuf::from(
        std::env::var_os("BETTER_CUI_FAVORITE_BRIDGE").context("需要隔离浏览器测试目录")?,
    );
    let mut a = App::new(
        crate::graph::load(&dir.join("browser.json"))?,
        None,
        String::new(),
    );
    edit_and_sort(&mut a)?;
    crate::graph::write_new_json(&dir.join("rust.json"), &a.doc)?;
    Ok(())
}

/// 在内存副本中对每张画布的第一项普通参数加星。切回根图后一次
/// 检查所有来源，最后逐项撤销。原文件只读，测试日志里只记录数量。
#[test]
#[ignore = "需要本地工作流与离线节点目录"]
fn favorite_local_scopes() -> Result<()> {
    let root = std::env::var_os("BETTER_CUI_TEXT_WORKFLOWS").context("缺少工作流目录")?;
    let catalog = std::env::var_os("BETTER_CUI_IMPORT_CATALOG").context("缺少节点快照")?;
    let info: V = serde_json::from_slice(&std::fs::read(catalog)?)?;
    let (mut files, mut graphs, mut selected, mut nested) = (0, 0, 0, 0);
    for entry in std::fs::read_dir(root)? {
        let path = entry?.path();
        if !path
            .extension()
            .is_some_and(|e| e.eq_ignore_ascii_case("json"))
        {
            continue;
        }
        let doc = crate::graph::load(&path)?;
        let mut a = App::new(doc.clone(), None, String::new());
        a.use_snapshot(info.clone())?;
        let ctx = Context::default();
        files += 1;
        let mut expected = vec![];
        for scope in std::iter::once(None).chain((0..subgraphs(&doc).len()).map(Some)) {
            graphs += 1;
            a.navigate(scope);
            a.inspect_all();
            tick(&ctx, &mut a, vec![]);
            let candidate = a.sections.cache.as_ref().unwrap().iter().find_map(|g| {
                let id = address(&doc, scope, g.idx)?;
                g.slots.iter().find_map(|&i| {
                    let k = &g.fields[i];
                    (!entries(&doc).iter().any(|v| matches(v, &id, k))).then(|| (g.idx, k.clone()))
                })
            });
            if let Some((idx, k)) = candidate {
                a.toggle_favorite(idx, &k);
                expected.push((scope, idx, k));
                selected += 1;
                nested += usize::from(scope.is_some());
            }
        }
        a.navigate(None);
        a.inspect_favorites();
        tick(&ctx, &mut a, vec![]);
        let actual = a.sections.cache.as_ref().unwrap();
        for (scope, idx, k) in &expected {
            assert!(
                actual
                    .iter()
                    .any(|g| g.scope == *scope && g.idx == *idx && g.fields[g.slots[0]] == *k)
            );
        }
        for _ in expected {
            a.history(false);
        }
        assert!(a.doc == doc && a.serial == 0 && a.undo.is_empty());
    }
    assert!(files > 0 && selected > 0);
    println!(
        "favorite_audit files={files} graphs={graphs} added={selected} nested={nested} undo=match untouched=true submitted=0"
    );
    Ok(())
}

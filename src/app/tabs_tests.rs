//! 标签页通过实际输入、落盘重开、后台回执和真实任务验证，避免只测标题栏。
use super::*;
use egui::{Context, Modifiers};

fn setup() -> Result<App> {
    Ok(App::new(parse(crate::SAMPLE)?, None, String::new()))
}

#[test]
fn tabs_history_camera_and_save_protection() -> Result<()> {
    let tmp = tempfile::tempdir()?;
    let first = tmp.path().join("甲.json");
    let other = tmp.path().join("乙.json");
    let doc = parse(include_str!("../../examples/subgraph.json"))?;
    save(&doc, &first)?;
    save(&parse(crate::BATCH)?, &other)?;
    let mut app = App::new(doc.clone(), Some(first.clone()), String::new());
    app.navigate(Some(0));
    app.canvas.fit = false;
    app.canvas.zoom = 1.25;
    app.canvas.offset = vec2(75., -80.);
    app.canvas.selected = vec![0];
    app.inspector = true;
    app.checkpoint();
    app.edit()["nodes"][0]["title"] = json!("未保存修改");
    let edited = app.doc.clone();
    app.open(Some(other.clone()))?;
    assert_eq!(app.tab_count(), 2);
    assert!(app.sub.is_none() && app.undo.is_empty() && !app.inspector);
    assert!(app.write_document(&first).is_err());
    assert!(load(&first)? == doc);
    let saved_other = app.doc.clone();
    app.checkpoint();
    app.edit()["nodes"][0]["title"] = json!("独立历史");
    app.history(false);
    assert!(app.doc == saved_other);
    app.open(Some(tmp.path().join(".").join("甲.json")))?;
    assert_eq!(app.tab_count(), 2);
    assert_eq!(app.sub, Some(0));
    assert!(app.inspector && app.doc == edited);
    assert_eq!(app.canvas.zoom, 1.25);
    assert_eq!(app.canvas.offset, vec2(75., -80.));
    assert_eq!(app.canvas.selected, [0]);
    app.history(false);
    assert!(app.doc == doc);
    app.history(true);
    app.write_document(&first)?;
    assert!(load(&first)? == edited && load(&other)? == saved_other);
    app.activate(1)?;
    app.history(true);
    assert_eq!(app.g()["nodes"][0]["title"], "独立历史");
    Ok(())
}

#[test]
fn tabs_background_callbacks_and_reopening() -> Result<()> {
    let mut app = setup()?;
    let ctx = Context::default();
    app.serial = 1;
    app.runs.insert(1, "job-one".into());
    app.tabs.bind(1);
    app.open(None)?;
    app.serial = 2;
    app.runs.insert(2, "job-two".into());
    app.tabs.bind(2);
    for (seq, msg) in [(2, "B"), (1, "A")] {
        app.run_event(&ctx, seq, Event::Started(seq + 300));
        app.run_event(&ctx, seq, Event::Text("6".into(), msg.into()));
        app.run_event(
            &ctx,
            seq,
            Event::Progress("6".into(), seq as f32 * 0.25, None),
        );
    }
    assert_eq!(app.gallery.text["6"], "B");
    assert_eq!(app.progress, 0.5);
    app.activate(0)?;
    assert_eq!(app.gallery.text["6"], "A");
    assert_eq!(app.progress, 0.25);
    app.close_current();
    assert_eq!(app.tab_count(), 1);
    assert_eq!(app.gallery.text["6"], "B");
    app.open(None)?;
    app.run_event(&ctx, 1, Event::Text("6".into(), "late".into()));
    app.run_event(&ctx, 1, Event::Finished("A done".into()));
    app.run_event(&ctx, 2, Event::Finished("B done".into()));
    assert!(!app.working() && app.gallery.text.is_empty());
    assert_eq!(app.status, "工作流已打开");
    app.activate(0)?;
    assert_eq!(app.status, "B done");
    app.close_current();
    app.close_current();
    assert_eq!(app.tab_count(), 1);
    assert!(list(&app.doc["nodes"]).is_empty());
    Ok(())
}

#[test]
fn tabs_clear_all_caches_while_retaining_seeds_and_text() -> Result<()> {
    let mut app = setup()?;
    let ctx = Context::default();
    for id in 1..=3 {
        if id > 1 {
            app.open(None)?;
        }
        app.gallery.seeds.insert(("".into(), "6".into()), id);
        app.gallery.text.insert("6".into(), format!("文本{id}"));
        app.gallery
            .input(&ctx, "img", egui::ColorImage::filled([16, 16], C::BLUE));
    }
    app.clear_previews()?;
    for i in 0..3 {
        app.activate(i)?;
        assert!(app.gallery.nodes.is_empty());
        assert_eq!(app.gallery.text["6"], format!("文本{}", i + 1));
        assert_eq!(app.gallery.seeds[&("".into(), "6".into())], (i + 1) as i64);
    }
    Ok(())
}

#[test]
fn tabs_shortcuts_and_pointer() -> Result<()> {
    let ctx = Context::default();
    let mut app = setup()?;
    let doc = app.doc.clone();
    // 两次相邻的 Tab 必须发出松开事件，否则 egui 会把第二次视为长按重复。
    let key = |a: &mut App, k, mods| {
        for pressed in [true, false] {
            super::tests::tick(
                &ctx,
                a,
                vec![
                    egui::Event::ModifiersChanged(if pressed { mods } else { Modifiers::NONE }),
                    egui::Event::Key {
                        key: k,
                        physical_key: None,
                        pressed,
                        repeat: false,
                        modifiers: mods,
                    },
                ],
            );
        }
    };
    key(&mut app, Key::N, Modifiers::COMMAND);
    assert!(app.tab_count() == 2 && list(&app.doc["nodes"]).is_empty());
    key(&mut app, Key::Tab, Modifiers::COMMAND);
    assert!(app.doc == doc);
    key(&mut app, Key::Tab, Modifiers::COMMAND | Modifiers::SHIFT);
    assert!(list(&app.doc["nodes"]).is_empty());
    // 通过真实指针命中首个标签，确认下方画布不会被点击穿透。
    super::tests::gesture(&ctx, &mut app, egui::pos2(77., 66.), egui::pos2(77., 66.));
    assert!(app.doc == doc && app.canvas.selected.is_empty());
    key(&mut app, Key::W, Modifiers::COMMAND);
    assert!(app.tab_count() == 1 && list(&app.doc["nodes"]).is_empty());
    app.busy = true;
    key(&mut app, Key::N, Modifiers::COMMAND);
    assert_eq!(app.tab_count(), 1);
    Ok(())
}

#[test]
fn tabs_load_errors_leave_unsaved_graph_intact() -> Result<()> {
    let mut app = setup()?;
    app.checkpoint();
    app.edit()["nodes"][0]["title"] = json!("未保存");
    let before = app.doc.clone();
    let tmp = tempfile::tempdir()?;
    let bad = tmp.path().join("bad.json");
    std::fs::write(&bad, b"{invalid")?;
    assert!(app.open(Some(bad.clone())).is_err());
    assert!(app.doc == before && app.tab_count() == 1);
    let good = tmp.path().join("good.json");
    save(&parse(crate::BATCH)?, &good)?;
    app.open_files(vec![bad, good.clone(), good]);
    assert_eq!(app.tab_count(), 2);
    assert!(app.status.contains("1 份"));
    app.activate(0)?;
    assert!(app.doc == before && app.undo.len() == 1);
    Ok(())
}

#[test]
#[ignore = "在项目隔离后端提交四图合成示例，收到入队回执即切页"]
fn tabs_queued_roundtrip() -> Result<()> {
    let base = std::env::var("BETTER_CUI_TEST_SERVER")?;
    ensure!(base == "http://127.0.0.1:18189", "需要独立的测试服务");
    let ctx = Context::default();
    let mut app = App::new(parse(crate::BATCH)?, None, base);
    app.start(true);
    while app.busy {
        let e = app.rx.recv_timeout(Duration::from_secs(20))?;
        app.event(&ctx, e);
    }
    ensure!(app.working(), "提交失败");
    app.open(None)?;
    let current = app.doc.clone();
    while app.working() {
        let e = app.rx.recv_timeout(Duration::from_secs(20))?;
        app.event(&ctx, e);
    }
    assert!(app.doc == current && app.gallery.nodes.is_empty());
    app.activate(0)?;
    assert_eq!(app.gallery.nodes["6"].len(), 4);
    assert_eq!(app.tab_count(), 2);
    println!("tabs_queued images=4 background=match active=untouched");
    Ok(())
}

/// 仅内存操作。测试目录来自显式环境变量，不上传、更改或打印用户的工作流。
#[test]
fn tabs_local_history_isolation() -> Result<()> {
    let Some(folder) = std::env::var_os("BETTER_CUI_TEXT_WORKFLOWS") else {
        return Ok(());
    };
    let mut paths = vec![];
    for file in std::fs::read_dir(folder)? {
        let path = file?.path();
        if path.is_file()
            && path
                .extension()
                .is_some_and(|e| e.eq_ignore_ascii_case("json"))
        {
            paths.push(path);
        }
    }
    paths.sort();
    let Some(first) = paths.first() else {
        return Ok(());
    };
    let mut app = App::new(load(first)?, Some(first.clone()), String::new());
    for (i, path) in paths.iter().enumerate() {
        app.open(Some(path.clone()))?;
        app.checkpoint();
        app.edit()["tabs_test_marker"] = json!(i);
        app.canvas.fit = false;
        app.canvas.offset = vec2(i as f32, -100.);
    }
    assert_eq!(app.tab_count(), paths.len());
    for (i, path) in paths.iter().enumerate().rev() {
        app.activate(i)?;
        assert_eq!(app.doc["tabs_test_marker"], i);
        assert_eq!(app.canvas.offset, vec2(i as f32, -100.));
        app.history(false);
        assert!(app.doc == load(path)?);
        app.history(true);
        assert_eq!(app.doc["tabs_test_marker"], i);
    }
    println!(
        "tabs_local pages={} camera=match undo=match redo=match",
        paths.len()
    );
    Ok(())
}

/// 最小 RIFF/EXIF 即可验证拖放分流。无像素块，误进播放器会直接出错。
#[test]
fn tabs_drop_webp_workflow() -> Result<()> {
    let tmp = tempfile::tempdir()?;
    let path = tmp.path().join("graph.WEBP");
    let mut exif = b"Exif\0\0II*\0\x08\0\0\0\x01\0\x0f\x01\x02\0".to_vec();
    let payload = format!("workflow:{}\0", crate::SAMPLE);
    exif.extend((payload.len() as u32).to_le_bytes());
    exif.extend([26, 0, 0, 0, 0, 0, 0, 0]);
    exif.extend(payload.as_bytes());
    let mut riff = b"RIFF\0\0\0\0WEBPEXIF".to_vec();
    riff.extend((exif.len() as u32).to_le_bytes());
    riff.extend(exif);
    if riff.len() % 2 == 1 {
        riff.push(0)
    }
    let size = (riff.len() - 8) as u32;
    riff[4..8].copy_from_slice(&size.to_le_bytes());
    std::fs::write(&path, &riff)?;
    let mut app = setup()?;
    app.open_files(vec![path.clone(), path.clone()]);
    assert_eq!(app.tab_count(), 2);
    assert!(!app.busy && app.doc == parse(crate::SAMPLE)?);
    assert!(std::fs::read(path)? == riff);
    Ok(())
}

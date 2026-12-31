//! 通过原生输入与完整文档比较，验证每次应用仅触及现稿，取消无副作用。
use super::*;
use crate::app::tests::{gesture, text_control, tick};

fn fixture() -> Result<App> {
    let mut a = App::new(
        parse(include_str!("../../examples/timeline-recovery.json"))?,
        None,
        String::new(),
    );
    a.inspect_node("1")?;
    Ok(a)
}

fn set_text(n: &mut V, raw: &str) {
    n["widgets_values"][1] = json!(raw);
    n["widgets_values_named"]["timeline"] = json!(raw);
}

#[test]
fn timing_pointer_apply_cancel_reopen() -> Result<()> {
    let mut a = fixture()?;
    let before = a.doc.clone();
    let ctx = egui::Context::default();
    for _ in 0..4 {
        tick(&ctx, &mut a, vec![]);
    }
    let at = text_control(&ctx, &mut a, "编辑音频时段", 1100.);
    gesture(&ctx, &mut a, at, at);
    for _ in 0..4 {
        tick(&ctx, &mut a, vec![]);
    }
    let mut last = [1., 4.];
    // 同一色条连续做三种手势，检验动态命中区和拖动起点。
    for step in 0..3 {
        let bar = a.timing.as_ref().unwrap().bars[1];
        let p = match step {
            0 => bar.center(),
            1 => bar.left_center() + vec2(3., 0.),
            _ => bar.right_center() - vec2(3., 0.),
        };
        gesture(&ctx, &mut a, p, p + vec2(34., 0.));
        let editor = a.timing.as_ref().unwrap();
        assert_eq!(editor.active, 1);
        let [start, end] = editor.rows[1].times;
        match step {
            0 => assert!(start > last[0] && (end - start - 3.).abs() < 1e-9),
            1 => assert!(start > last[0] && end == last[1]),
            _ => assert!(start == last[0] && end > last[1]),
        }
        last = [start, end];
        assert_eq!(a.doc, before);
        assert!(a.undo.is_empty());
    }
    let mut expected = before.clone();
    let raw = text(&expected["nodes"][0]["widgets_values"][1]).replacen(
        "1-4:",
        &format!("{}-{}:", last[0], last[1]),
        1,
    );
    set_text(&mut expected["nodes"][0], &raw);
    assert_ne!(expected, before);
    let apply = text_control(&ctx, &mut a, "应用时段", 0.);
    gesture(&ctx, &mut a, apply, apply);
    assert!(a.timing.is_none());
    assert_eq!(a.doc, expected);
    let dir = tempfile::tempdir()?;
    let file = dir.path().join("edited.json");
    save(&a.doc, &file)?;
    assert_eq!(load(&file)?, expected);
    // 只向隔离浏览器导出这个固定合成图。已有同名文件时拒绝覆盖。
    if std::env::var("BETTER_CUI_TIMING_EXPORT").as_deref() == Ok("1") {
        let mut out = std::fs::File::create_new("target/audio-timing-example.json")?;
        std::io::copy(&mut std::fs::File::open(&file)?, &mut out)?;
    }
    a.history(false);
    assert_eq!(a.doc, before);
    a.history(true);
    assert_eq!(a.doc, expected);
    a.inspect_node("1")?;
    a.open_timing()?;
    a.timing.as_mut().unwrap().rows[0].body = "修改后放弃".into();
    for _ in 0..4 {
        tick(&ctx, &mut a, vec![]);
    }
    let cancel = text_control(&ctx, &mut a, "取消", 0.);
    gesture(&ctx, &mut a, cancel, cancel);
    assert!(a.timing.is_none());
    assert_eq!(a.doc, expected);
    println!("timing_pointer move=ok start=ok end=ok cancel=ok undo=match redo=match reopen=match");
    Ok(())
}

#[test]
fn timing_utf8_spans_limits_and_guards() -> Result<()> {
    let mut a = fixture()?;
    let raw = "# 标题\r\n  01.00 - 02.5 :  中文: 01.00  \r\n备注:重复\r\n0-3:\t  \r\n2-4:尾行";
    set_text(&mut a.doc["nodes"][0], raw);
    let mut e = Editor::new(&a, 0)?;
    a.apply_timing(&e)?;
    assert!(a.undo.is_empty());
    e.rows[0].times[1] = 3.125;
    e.rows[1].body = "重叠".into();
    e.rows[2].body = "尾行: 你好".into();
    e.select(0);
    assert_eq!(
        e.render()?,
        "# 标题\r\n  01.00 - 3.125 :  中文: 01.00  \r\n备注:重复\r\n0-3:\t  重叠\r\n2-4:尾行: 你好"
    );
    for end in ["", "NaN", "Infinity", "1", "-2", "100000001"] {
        e.fields[1] = end.into();
        assert!(a.apply_timing(&e).is_err());
    }
    e.select(0);
    e.fields[0] = "-0".into();
    assert_eq!(e.valid_fields().unwrap()[0].to_string(), "0");
    e.rows[2].body = "x".repeat(LIMIT);
    assert!(e.render().is_err());
    e.rows[2].body = "换\n2-3: 新时段".into();
    assert!(e.render().is_err());
    e.rows[2].body = "合法".into();
    a.doc["nodes"][0]["inputs"][4]["link"] = json!(4);
    assert!(a.apply_timing(&e).is_err());
    assert!(Editor::new(&a, 0).is_err());
    a.doc["nodes"][0]["inputs"][4]["link"] = V::Null;
    a.doc["nodes"][0]["widgets_values_named"]["timeline"] = json!("有冲突");
    assert!(Editor::new(&a, 0).is_err());
    assert!(a.undo.is_empty());
    assert!(parse_rows(&"1-2:x\n".repeat(MAX_ROWS + 1)).is_err());
    assert!(parse_rows("0-0: x\n1-NaN:y")?.is_empty());
    let drag = Drag {
        index: 0,
        handle: Handle::Move,
        initial: [0.1, 1.1],
        scale: 0.1,
        origin_x: 0.,
    };
    assert_eq!(drag.moved(2.), [0.3, 1.3]);
    assert_eq!(drag.moved(-50.), [0., 1.]);
    println!(
        "timing_guards utf8=ok crlf=ok overlap=ok conflict=blocked wired=blocked stale=blocked"
    );
    Ok(())
}

/// 本机只读比对。全部验证在无文件路径的副本上进行，不输出用户正文。
#[test]
fn timing_local() -> Result<()> {
    let Some(dir) = std::env::var_os("BETTER_CUI_TEXT_WORKFLOWS") else {
        return Ok(());
    };
    let (mut files, mut count, mut rows, mut lines) = (0, 0, 0, 0);
    let (mut tails, mut copies) = (0, 0);
    for entry in std::fs::read_dir(dir)? {
        let file = entry?;
        if !file.file_type()?.is_file()
            || !file
                .path()
                .extension()
                .is_some_and(|ext| ext.eq_ignore_ascii_case("json"))
        {
            continue;
        }
        files += 1;
        let doc = load(&file.path())?;
        for (idx, n) in list(&doc["nodes"]).iter().enumerate() {
            if !loop_video::timeline(n) || timeline_recovery::wired(n) {
                continue;
            }
            let mut a = App::new(doc.clone(), None, String::new());
            let mut edit = Editor::new(&a, idx)?;
            let raw = text(&n["widgets_values"][1]);
            lines += raw.lines().count();
            rows += edit.rows.len();
            // 逐段在内存副本试改续行，再复制并删去副本。按原始字节和完整文档
            // 比较，失败也只输出统计，避免测试日志暴露用户提示词。
            ensure!(edit.render()? == raw, "打开时改动了原文");
            for i in 0..edit.rows.len() {
                let cue = &edit.rows[i];
                tails += cue.body.matches('\n').count();
                if cue.body.contains('\n') {
                    let mut changed = Editor::new(&a, idx)?;
                    changed.rows[i].body.push_str(" +");
                    let mut wanted = raw.to_owned();
                    wanted.insert_str(cue.source[2].end, " +");
                    ensure!(changed.render()? == wanted, "续行修改超出目标");
                }
                if edit.rows.len() < MAX_ROWS
                    && cue.times[1] * 2. - cue.times[0] <= MAX_SECONDS
                    && raw.len() + cue.block.len() + 96 < LIMIT
                {
                    let mut copy = Editor::new(&a, idx)?;
                    copy.select(i);
                    copy.restructure(blocks::Action::Duplicate)?;
                    ensure!(copy.rows[i + 1].body == cue.body, "多行复制不一致");
                    copy.restructure(blocks::Action::Delete)?;
                    ensure!(copy.render()? == raw, "删去副本后格式有变化");
                    copies += 1;
                }
            }
            if edit.rows.is_empty() {
                continue;
            }
            let i = edit.rows.len() - 1;
            let last = &mut edit.rows[i];
            last.times[1] += 0.25;
            let mut body = raw.to_owned();
            body.replace_range(last.source[1].clone(), &last.times[1].to_string());
            edit.select(i);
            a.apply_timing(&edit)?;
            let mut expected = doc.clone();
            let target = &mut expected["nodes"][idx];
            target["widgets_values"][1] = json!(body);
            if target["widgets_values_named"].is_object() {
                target["widgets_values_named"]["timeline"] = json!(body);
            }
            ensure!(a.doc == expected && expected != doc, "时段修改与预期不一致");
            a.history(false);
            ensure!(a.doc == doc, "撤销后未恢复原工作流");
            count += 1;
        }
    }
    println!(
        "timing_local files={files} editors={count} lines={lines} cues={rows} continuations={tails} duplicated_removed={copies} edit=exact undo=match submitted=0"
    );
    Ok(())
}

/// 合成图通过完整指针和粘贴路径插入、拆分、复制、删除。只导出经整图
/// 比较的固定样例，供原版浏览器重开，避免将用户文档送进对照环境。
#[test]
fn timing_blocks_click_and_reopen() -> Result<()> {
    let mut a = fixture()?;
    let before = a.doc.clone();
    let ctx = egui::Context::default();
    let click = |a: &mut App, label: &str| {
        for _ in 0..4 {
            tick(&ctx, a, vec![]);
        }
        let p = text_control(&ctx, a, label, 0.);
        gesture(&ctx, a, p, p);
    };
    a.open_timing()?;
    click(&mut a, "新增时段");
    assert_eq!(a.timing.as_ref().unwrap().active, 1);
    click(&mut a, "输入提示词，按回车添加续行");
    tick(
        &ctx,
        &mut a,
        vec![egui::Event::Paste("近处雨滴\n  金属棚顶：左右交替".into())],
    );
    click(&mut a, "从中点拆分");
    let e = a.timing.as_ref().unwrap();
    assert_eq!(e.rows.len(), 6);
    assert_eq!(e.active, 2);
    assert_eq!(e.rows[1].times, [1., 2.]);
    assert_eq!(e.rows[2].times, [2., 3.]);
    assert_eq!(e.rows[2].body, "近处雨滴\n  金属棚顶：左右交替");
    click(&mut a, "复制到段尾");
    assert_eq!(a.timing.as_ref().unwrap().rows[3].times, [3., 4.]);
    click(&mut a, "删除时段…");
    click(&mut a, "保留本段");
    assert_eq!(a.timing.as_ref().unwrap().rows.len(), 7);
    click(&mut a, "删除时段…");
    click(&mut a, "确认删除本段");
    assert_eq!(a.timing.as_ref().unwrap().rows.len(), 6);
    assert!(a.undo.is_empty() && a.doc == before);
    click(&mut a, "应用时段");
    let mut expected = before.clone();
    let wanted = text(&before["nodes"][0]["widgets_values"][1]).replacen(
        "1-4:",
        "1-2: 近处雨滴\n  金属棚顶：左右交替\n2-3: 近处雨滴\n  金属棚顶：左右交替\n1-4:",
        1,
    );
    set_text(&mut expected["nodes"][0], &wanted);
    assert!(a.timing.is_none() && a.doc == expected && a.undo.len() == 1);
    let dir = tempfile::tempdir()?;
    let path = dir.path().join("sample.json");
    save(&a.doc, &path)?;
    assert_eq!(load(&path)?, expected);
    if std::env::var("BETTER_CUI_BLOCK_EXPORT").as_deref() == Ok("1") {
        let mut dest = std::fs::File::create_new("target/cueqa-blocks.json")?;
        std::io::copy(&mut std::fs::File::open(&path)?, &mut dest)?;
    }
    a.history(false);
    assert_eq!(a.doc, before);
    a.history(true);
    assert_eq!(a.doc, expected);
    a.inspect_node("1")?;
    a.open_timing()?;
    click(&mut a, "新增时段");
    click(&mut a, "取消");
    assert!(a.timing.is_none() && a.doc == expected);
    println!(
        "timing_blocks add=paste split=match duplicate=match delete=confirmed cancel=match save=match undo=match redo=match"
    );
    Ok(())
}

#[test]
fn timing_blocks_separators_limits_and_empty() -> Result<()> {
    use blocks::Action::*;
    let mut app = fixture()?;
    let raw =
        "# 备注\r\n  01.00 - 03.00 :  雨声  \r\n  风声\n第三行\r\n// 保留\r\n\r\n说明\n0-2: 钟声";
    set_text(&mut app.doc["nodes"][0], raw);
    let mut e = Editor::new(&app, 0)?;
    assert_eq!(e.rows[0].body, "雨声  \n  风声\n第三行");
    assert_eq!(e.render()?, raw);
    e.rows[0].body = "雨声  \n  弱风\n第三行".into();
    let edited = raw.replace("风声", "弱风");
    assert_eq!(e.render()?, edited);
    e.restructure(Split)?;
    assert_eq!(
        e.render()?,
        edited.replace(
            "03.00 :  雨声",
            "2 :  雨声  \r\n  弱风\n第三行\r\n  2 - 03.00 :  雨声"
        )
    );
    e.restructure(Delete)?;
    e.restructure(Delete)?;
    e.restructure(Delete)?;
    assert!(e.rows.is_empty());
    let remaining = "# 备注\r\n// 保留\r\n\r\n说明\n";
    assert_eq!(e.render()?, remaining);
    e.restructure(Add)?;
    assert_eq!(e.rows[0].times, [0., 2.]);
    assert_eq!(e.render()?, format!("{remaining}0-2: \n"));
    e.restructure(Delete)?;
    assert_eq!(e.render()?, remaining);
    app.apply_timing(&e)?;
    app.history(false);
    assert_eq!(app.doc["nodes"][0]["widgets_values"][1], raw);
    set_text(&mut app.doc["nodes"][0], "");
    let mut e = Editor::new(&app, 0)?;
    e.restructure(Add)?;
    e.restructure(Duplicate)?;
    assert_eq!(e.render()?, "0-2: \n2-4: ");
    e.restructure(Delete)?;
    assert_eq!(e.render()?, "0-2: ");
    let current = e.raw.clone();
    for invalid in [
        "风声\n\n注释",
        "风声\n# 注释",
        "风声\n// 注释",
        "风声\n1-2: 尾音",
    ] {
        e.rows[0].body = invalid.into();
        assert!(e.restructure(Split).is_err());
        assert_eq!(e.raw, current);
        assert_eq!(e.rows[0].body, invalid);
    }
    for invalid in [
        "0-2: x\n".repeat(MAX_ROWS),
        format!("0-2: {}", "界".repeat(64000)),
        "1-100000000: x".into(),
    ] {
        set_text(&mut app.doc["nodes"][0], &invalid);
        let mut e = Editor::new(&app, 0)?;
        assert!(e.restructure(Duplicate).is_err());
        assert_eq!(e.render()?, invalid);
    }
    println!(
        "timing_blocks mixed_eol=match comments=match empty=match overflow=blocked invalid=kept"
    );
    Ok(())
}

/// 窄色条不能让换行把标题推到视口外。直接检查发送给 CPU 光栅器的文本布局。
#[test]
fn timing_blocks_bar_layout() -> Result<()> {
    let ctx = egui::Context::default();
    let mut app = App::new(
        parse(include_str!("../../examples/audio-blocks.json"))?,
        None,
        String::new(),
    );
    app.inspect_node("1")?;
    app.open_timing()?;
    let mut draws = 0;
    for _ in 0..5 {
        let mut output = ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(1440., 900.))),
                ..Default::default()
            },
            |ui| app.ui(ui),
        );
        output.textures_delta.clear();
        let bar = app.timing.as_ref().unwrap().bars[0];
        for shape in output.shapes {
            if let egui::Shape::Text(t) = shape.shape
                && bar.contains(t.pos)
                && t.galley.text().starts_with("近处雨滴")
            {
                assert_eq!(t.galley.rows.len(), 1);
                assert!(!t.galley.text().contains('\n'));
                assert!(t.pos.y + t.galley.size().y <= bar.bottom());
                draws += 1;
            }
        }
    }
    ensure!(draws > 0, "未找到可见的单行摘要");
    Ok(())
}

/// 低分辨率或高 DPI 后的可用空间可能只剩几百个逻辑点。滚动外层弹窗
/// 必须能到达「应用」，同时不能让底层画布缩放或写入任何工作流参数。
#[test]
fn timing_blocks_compact_window() -> Result<()> {
    let mut app = fixture()?;
    let before = app.doc.clone();
    let ctx = egui::Context::default();
    app.open_timing()?;
    // inspect_node 在第一帧根据实际可用区域自动适配。用滚轮注入前
    // 一帧作为基准，避免把首次定位产生的缩放计为来自弹窗的滚动。
    let mut baseline = None;
    let screen = Rect::from_min_size(Pos2::ZERO, vec2(640., 360.));
    let mut reached = false;
    for frame in 0..32 {
        if frame == 6 {
            baseline = Some((app.canvas.zoom, app.canvas.offset));
        }
        let events = if frame > 5 {
            vec![
                egui::Event::PointerMoved(pos2(305., 60.)),
                egui::Event::MouseWheel {
                    unit: egui::MouseWheelUnit::Point,
                    delta: vec2(0., -65.),
                    phase: egui::TouchPhase::Move,
                    source: egui::MouseWheelSource::Unknown,
                    modifiers: egui::Modifiers::NONE,
                },
            ]
        } else {
            vec![]
        };
        let mut output = ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(screen),
                events,
                ..Default::default()
            },
            |ui| app.ui(ui),
        );
        output.textures_delta.clear();
        for shape in output.shapes {
            if let egui::Shape::Text(t) = shape.shape
                && t.galley.text() == "应用时段"
                && frame > 5
                && screen
                    .intersect(shape.clip_rect)
                    .contains_rect(Rect::from_min_size(t.pos, t.galley.size()))
            {
                reached = true;
            }
        }
    }
    ensure!(reached, "小窗口内无法滚动到应用按钮");
    ensure!(app.timing.is_some(), "滚动时弹窗意外关闭");
    ensure!(before == app.doc, "滚动时文档发生变化");
    ensure!(
        baseline == Some((app.canvas.zoom, app.canvas.offset)),
        "滚轮改变了底层画布的位置或缩放"
    );
    println!("timing_compact size=640x360 apply=visible canvas=unchanged");
    Ok(())
}

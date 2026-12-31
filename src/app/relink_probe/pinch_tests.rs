//! 全部输入经 Cpu::frame 和真实画布处理。只在内存中读取工作流，
//! 不连接后端、不写回文件。触摸序列同时模拟 egui-winit 的首指左键。
use super::*;
use crate::native::Cpu;

struct Window {
    cpu: Cpu,
    app: App,
    time: f64,
}

impl Window {
    fn new(doc: V) -> Self {
        let mut w = Self {
            cpu: Cpu::new(),
            app: App::new(doc, None, String::new()),
            time: 0.,
        };
        w.app.canvas.fit = false;
        w.app.canvas.offset = vec2(200., 240.);
        for _ in 0..3 {
            w.frame(vec![]);
        }
        w
    }

    fn frame(&mut self, events: Vec<Event>) {
        self.time += 0.05;
        self.cpu.camera_frame(&mut self.app, self.time, events);
    }

    fn touch(&mut self, id: u64, phase: TouchPhase, p: Pos2) {
        let mut events = Vec::new();
        contact(&mut events, id, phase, p);
        self.frame(events);
    }

    fn clean(&self) {
        assert!(self.app.doc == self.app.saved);
        assert!(self.app.undo.is_empty() && self.app.redo.is_empty());
        assert!(self.app.widget.is_none() && self.app.search.is_none());
        assert!(!self.cpu.ctx.input(|i| i.pointer.any_down()));
    }

    fn view(&self, [z, x, y]: [f32; 3]) {
        let (offset, zoom) = self.app.camera();
        assert!(
            (zoom - z).abs() < 0.0001 && (offset - vec2(x, y)).length() < 0.001,
            "zoom={zoom} offset={offset:?}"
        );
    }
}

#[test]
fn pinch_native_zoom_and_guards() -> Result<()> {
    let mut w = Window::new(parse(crate::SAMPLE)?);
    let anchor = pos2(740., 520.);
    w.frame(vec![Event::PointerMoved(anchor), Event::Zoom(1.25)]);
    w.view([1.25, 65., 170.]);
    // 触控板围绕上一帧光标缩放，不需要每次都有光标移动事件。
    w.frame(vec![Event::Zoom(0.8)]);
    w.view([1., 200., 240.]);
    w.frame(vec![Event::Zoom(1.005), Event::Zoom(1.005)]);
    let z = 1.005_f32 * 1.005;
    w.view([z, 740. - 540. * z, 520. - 280. * z]);
    w.frame(vec![Event::Zoom(1. / z)]);
    w.view([1., 200., 240.]);
    w.app.minimap.visible = true;
    w.frame(vec![]);
    let mini = w.app.minimap.last_panel.unwrap().center();
    w.frame(vec![Event::PointerMoved(mini), Event::Zoom(1.3)]);
    w.view([1., 200., 240.]);
    w.app.inspector = true;
    w.frame(vec![]);
    w.frame(vec![
        Event::PointerMoved(pos2(1400., 502.)),
        Event::Zoom(2.),
    ]);
    w.view([1., 200., 240.]);
    // 右侧栏或小地图内起手，不应在进入中央画布时夺走输入。
    for start in [
        pos2(1400., 502.),
        w.app.minimap.last_panel.unwrap().center(),
    ] {
        w.touch(1, Start, anchor);
        w.touch(2, Start, start);
        w.touch(2, Move, pos2(900., 530.));
        w.touch(2, End, pos2(900., 530.));
        w.touch(1, End, anchor);
        w.view([1., 200., 240.]);
    }
    w.clean();
    Ok(())
}

#[test]
fn pinch_cancel_recovery_and_single_finger() -> Result<()> {
    let mut w = Window::new(parse(crate::SAMPLE)?);
    let a = pos2(275., 225.);
    let b = pos2(475., 225.);
    for cancel in [true, false] {
        w.touch(1, Start, a);
        w.touch(2, Start, b);
        w.touch(1, if cancel { Cancel } else { End }, a);
        // 主指消失后，剩余手指会收到额外的模拟鼠标移动。
        let mut events = vec![];
        contact(&mut events, 2, Move, b + vec2(80., 45.));
        events.push(Event::PointerMoved(b + vec2(80., 45.)));
        w.frame(events);
        w.touch(2, End, b);
        w.view([1., 200., 240.]);
        w.clean();
    }
    w.touch(1, Start, a);
    w.touch(2, Start, b);
    w.frame(vec![Event::WindowFocused(false)]);
    w.frame(vec![Event::WindowFocused(true)]);
    w.clean();
    // 重新进入单指手势后，正常拖节点、撤销只记一步，不能遗留双指捕获。
    let end = a + vec2(45., 30.);
    w.touch(1, Start, a);
    w.touch(1, Move, end);
    w.touch(1, End, end);
    assert_eq!(pair(&w.app.doc["nodes"][0]["pos"]), [45., 30.]);
    assert_eq!(w.app.undo.len(), 1);
    w.app.history(false);
    assert!(w.app.saved == w.app.doc);
    Ok(())
}

#[test]
fn pinch_intermediate_and_limits() -> Result<()> {
    let mut w = Window::new(parse(crate::SAMPLE)?);
    w.touch(1, Start, pos2(640., 520.));
    w.touch(2, Start, pos2(840., 520.));
    for (id, x, y, target) in [
        (1, 590., 520., [1.25, 46.25, 170.]),
        (2, 890., 520., [1.5, -67.5, 100.]),
        (2, 890., 600., [1.5524175, -95.71807, 123.92531]),
        (1, 590., 600., [1.5, -67.5, 180.]),
    ] {
        w.touch(id, Move, pos2(x, y));
        w.view(target);
    }
    w.touch(2, Move, pos2(592., 600.));
    assert_eq!(w.app.canvas.zoom, 0.1);
    w.touch(2, Move, pos2(3590., 600.));
    assert_eq!(w.app.canvas.zoom, 10.);
    w.touch(2, End, pos2(3590., 600.));
    w.touch(1, End, pos2(590., 600.));
    w.clean();
    Ok(())
}

#[test]
fn pinch_local_scopes() -> Result<()> {
    let Some(folder) = std::env::var_os("BETTER_CUI_TEXT_WORKFLOWS") else {
        return Ok(());
    };
    let (mut files, mut scopes, mut ports) = (0, 0, 0);
    for entry in std::fs::read_dir(folder)? {
        let path = entry?.path();
        if !path
            .extension()
            .is_some_and(|v| v.eq_ignore_ascii_case("json"))
        {
            continue;
        }
        let doc = load(&path)?;
        let mut w = Window::new(doc.clone());
        files += 1;
        for sub in std::iter::once(None).chain((0..subgraphs(&doc).len()).map(Some)) {
            w.app.navigate(sub);
            w.frame(vec![]);
            // 将真实连线起点放到第一指下。模拟捏合和平移后，接线、子图和选区不变。
            let layout = w.app.geometry.as_ref().unwrap();
            let port = list(&w.app.g()["nodes"])
                .iter()
                .enumerate()
                .find_map(|(i, node)| {
                    let slot = list(&node["outputs"])
                        .iter()
                        .position(|out| !list(&out["links"]).is_empty())?;
                    layout.socket_position(i, true, slot)
                });
            ports += usize::from(port.is_some());
            let origin = port
                .or_else(|| layout.rects.first().map(|r| r.center()))
                .unwrap_or(Pos2::ZERO);
            let a = pos2(640., 520.);
            let b = pos2(840., 520.);
            w.app.canvas.fit = false;
            w.app.canvas.zoom = 1.;
            w.app.canvas.offset = a - origin;
            w.frame(vec![]);
            let selected = w.app.canvas.selected.clone();
            let (offset, z) = w.app.camera();
            let mut events = vec![];
            contact(&mut events, 1, Start, a);
            contact(&mut events, 2, Start, b);
            w.frame(events);
            w.touch(1, Move, pos2(590., 520.));
            w.touch(2, Move, pos2(890., 520.));
            w.touch(1, End, pos2(590., 520.));
            w.touch(2, End, pos2(890., 520.));
            let expected = offset * 1.5 - vec2(367.5, 260.);
            ensure!(
                (w.app.canvas.offset - expected).length() < 0.03
                    && (w.app.canvas.zoom - z * 1.5).abs() < 0.001,
                "触摸缩放偏移不符"
            );
            ensure!(
                w.app.sub == sub && w.app.doc == doc && w.app.canvas.selected == selected,
                "工作流或选区发生变化"
            );
            w.clean();
            scopes += 1;
        }
    }
    println!("pinch_local files={files} scopes={scopes} ports={ports} written=0 submitted=0");
    Ok(())
}

/// 浏览器 wheel 事件以正数表示向下，egui 的纵向单位为内容滚动方向，符号相反。
#[test]
fn pinch_wheel_matrix() -> Result<()> {
    let mut w = Window::new(parse(crate::SAMPLE)?);
    let anchor = pos2(750., 450.);
    let mut count = 0;
    let wheel = |x, y, m| Event::MouseWheel {
        delta: vec2(x, y),
        unit: egui::MouseWheelUnit::Point,
        source: egui::MouseWheelSource::Unknown,
        phase: Move,
        modifiers: m,
    };
    for m in [Modifiers::NONE, Modifiers::CTRL, Modifiers::SHIFT] {
        for (dx, dy, z) in [
            (0., 120., 1.1),
            (0., 3., 1.1),
            (0., 1., 1.1),
            (0., -25., 1. / 1.1),
            (40., 0., 1.),
            (7., 12., 1.1),
        ] {
            w.app.canvas.zoom = 1.;
            w.app.canvas.offset = vec2(200., 240.);
            w.frame(vec![
                Event::ModifiersChanged(m),
                Event::PointerMoved(anchor),
                wheel(dx, dy, m),
            ]);
            w.view([z, 750. - 550. * z, 450. - 210. * z]);
            w.frame(vec![]);
            w.view([z, 750. - 550. * z, 450. - 210. * z]);
            count += 1;
        }
    }
    for (start, dy, z) in [
        (0.05, 1., 0.1),
        (0.1, -1., 0.1),
        (0.914, 1., 1.),
        (1.096, -1., 1.),
        (9.9, 1., 10.),
    ] {
        w.app.canvas.zoom = start;
        w.app.canvas.offset = vec2(200., 240.) * start;
        w.frame(vec![
            Event::ModifiersChanged(Modifiers::NONE),
            Event::PointerMoved(anchor),
            wheel(0., dy, Modifiers::NONE),
        ]);
        assert!((w.app.canvas.zoom - z).abs() < 0.0001);
    }
    w.frame(vec![
        wheel(0., 1., Modifiers::NONE),
        wheel(0., -1., Modifiers::NONE),
    ]);
    assert!((w.app.canvas.zoom - 10. / 1.1).abs() < 0.0001);
    w.clean();
    println!("pinch_wheel cases={count} limits=5 reversed_same_frame=true");
    Ok(())
}

/// 两根手指没有物理移动。不同触点的更新可能跨帧送达，不能把新旧坐标混用。
#[test]
fn dpi_pinch_rebases_after_lift() -> Result<()> {
    let mut w = Window::new(parse(crate::SAMPLE)?);
    let a = pos2(430., 390.);
    let b = pos2(630., 390.);
    let frame = |w: &mut Window, dpi: f32, contacts: &[(u64, TouchPhase, Pos2)]| {
        let mut events = vec![];
        for &(id, phase, p) in contacts {
            contact(&mut events, id, phase, (p.to_vec2() / dpi).to_pos2());
        }
        w.time += 0.05;
        w.cpu
            .camera_frame_at_dpi(&mut w.app, w.time, events, [1440, 900], dpi);
    };
    for dpi in [1.25, 1.5, 2., 1.] {
        w.touch(1, Start, a);
        w.touch(2, Start, b);
        // 首帧可能只收到显示变化，没有任何触摸事件。
        frame(&mut w, dpi, &[]);
        frame(&mut w, dpi, &[(1, Move, a)]);
        w.view([1., 200., 240.]);
        frame(&mut w, dpi, &[(2, Move, b)]);
        w.view([1., 200., 240.]);
        frame(&mut w, dpi, &[(1, End, a), (2, End, b)]);
        w.clean();

        // 完成一组新捏合，验证取消状态没有泄漏。
        let c = b + vec2(100., 0.);
        frame(&mut w, dpi, &[(1, Start, a), (2, Start, b)]);
        frame(&mut w, dpi, &[(2, Move, c)]);
        assert!((w.app.canvas.zoom - 1.5).abs() < 0.001);
        frame(&mut w, dpi, &[(2, End, c), (1, End, a)]);
        w.clean();
        w.app.canvas.zoom = 1.;
        w.app.canvas.offset = vec2(200., 240.);
        w.frame(vec![]);
    }
    Ok(())
}

/// 与 scripts/compat/pinch.py 的原版浏览器逐项对照。先变 CSS 尺寸，
/// 再保持逻辑窗口大小，只改变设备密度。此时用户没有在拖动画布。
#[test]
fn dpi_idle_viewport_matches_browser() -> Result<()> {
    let mut w = Window::new(parse(crate::SAMPLE)?);
    w.app.canvas.zoom = 1.5;
    w.app.canvas.offset = vec2(300., 360.);
    for (width, height, dpi) in [
        (1211., 803., 1.),
        (1356., 787., 1.),
        (1168., 822., 1.),
        (1440., 900., 1.),
        (1440., 900., 1.25),
        (1440., 900., 1.5),
        (1440., 900., 2.),
        (1440., 900., 1.),
    ] {
        let size = [(width * dpi) as usize, (height * dpi) as usize];
        for _ in 0..2 {
            w.time += 0.05;
            w.cpu
                .camera_frame_at_dpi(&mut w.app, w.time, vec![], size, dpi);
            w.view([1.5, 300., 360.]);
            w.clean();
        }
    }
    Ok(())
}

/// 对应 scripts/compat/touch_reroutes.py 的原版触摸事件。每次从全新窗口开始，
/// 如果预先发送鼠标移动，就会无意间点亮手柄并错过无悬停设备的真实路径。
#[test]
fn touch_stacked_routes() -> Result<()> {
    let sample = parse(include_str!("../../../examples/stacked-reroutes.json"))?;
    #[cfg(all(windows, feature = "metrics"))]
    let mut meter = crate::metrics::Meter::new()?;
    let mut cases = vec![];
    let mut blocked = 0;
    for (first, rotation) in [(2, 0), (2, 1), (2, 2), (6, 0), (5, 2)] {
        let mut doc = sample.clone();
        let points = doc["extra"]["reroutes"].as_array_mut().unwrap();
        let k = points.iter().position(|p| p["id"] == first).unwrap();
        points.swap(0, k);
        doc["floatingLinks"]
            .as_array_mut()
            .unwrap()
            .rotate_left(rotation);
        for z in [0.55, 1., 1.5] {
            for mode in ["body", "left", "right", "drop-left", "drop-right"] {
                let mut w = Window::new(doc.clone());
                let center = pos2(484., 120.);
                let left = mode.ends_with("left");
                let body = mode == "body";
                let pan = matches!(mode, "left" | "right");
                // 以画布实际布局的端口为目标。固定坐标即使还在拾取半径内，
                // 也会掩盖插槽偏移在不同缩放下产生的拖动距离差异。
                let layout = w.app.geometry.as_ref().unwrap();
                let dst = if body {
                    center + vec2(60., 60.)
                } else if left {
                    layout.socket_position(1, true, 0).unwrap()
                } else {
                    layout.socket_position(7, false, 0).unwrap()
                };
                w.app.canvas.zoom = z;
                let offset = vec2(640., 420.) - (center.to_vec2() + dst.to_vec2()) * (z * 0.5);
                w.app.canvas.offset = offset;
                w.frame(vec![]);
                let dx = if !pan {
                    0.
                } else if left {
                    -16.65
                } else {
                    16.65
                };
                let mut a = (center + vec2(dx, 0.)) * z + offset;
                let mut b = dst * z + offset;
                if mode.starts_with("drop") {
                    std::mem::swap(&mut a, &mut b);
                }
                let detail = format!("mode={mode} first={first} rotation={rotation} scale={z}");
                for i in 0..=5 {
                    let phase = match i {
                        0 => Start,
                        5 => End,
                        _ => Move,
                    };
                    w.touch(1, phase, a.lerp(b, i.min(4) as f32 / 4.));
                    #[cfg(all(windows, feature = "metrics"))]
                    meter.sample()?;
                }
                let delta = w.app.canvas.offset - offset;
                let unchanged = w.app.doc == doc;
                let incompatible =
                    mode == "drop-left" && first == 5 || mode == "drop-right" && first == 6;
                assert!(w.app.search.is_none() && w.app.serial == 0, "{detail}");
                assert_eq!(unchanged, pan || incompatible, "{detail}");
                assert!(
                    (delta - if pan { b - a } else { egui::Vec2::ZERO }).length() < 0.01,
                    "{detail} delta={delta:?}"
                );
                if unchanged {
                    w.clean();
                    blocked += usize::from(incompatible);
                } else {
                    crate::graph::verify_links(&w.app.doc)?;
                    let extra = &w.app.doc["extra"];
                    if body {
                        let xy = pair(&extra["reroutes"][0]["pos"]);
                        assert!(
                            (xy[0] - 544.).abs() < 0.01 && (xy[1] - 180.).abs() < 0.01,
                            "{detail} pos={xy:?}"
                        );
                    } else {
                        // 换源时扩展记录留在旧位置，仅边号改变。用实际连线
                        // 反查末点，不能把扩展数组的最后一项当成最后一条边。
                        let routes = crate::routes::Routes::read(&w.app.doc)?;
                        assert_eq!(
                            routes.paths.last().unwrap().last(),
                            Some(&first),
                            "{detail}"
                        );
                    }
                    assert_eq!(w.app.undo.len(), 1, "{detail}");
                    let after = w.app.doc.clone();
                    w.app.history(false);
                    assert!(w.app.doc == doc, "{detail}");
                    w.app.history(true);
                    assert!(w.app.doc == after, "{detail}");
                }
                cases.push(json!({
                    "after": w.app.doc, "first":first, "rotation":rotation,
                    "zoom": f64::from((z*100.).round())/100., "mode":mode,
                    "unchanged":unchanged, "delta":[delta.x,delta.y],"motion":[b.x-a.x,b.y-a.y]
                }));
            }
        }
    }
    assert_eq!(blocked, 6);
    #[cfg(all(windows, feature = "metrics"))]
    meter.report()?;
    if let Some(file) = std::env::var_os("BETTER_CUI_TOUCH_ROUTES") {
        std::fs::write(file, serde_json::to_vec(&cases)?)?;
    }
    println!(
        "touch_stacked cases={} blocked={blocked} pan=30 undo=match redo=match submitted=0",
        cases.len()
    );
    Ok(())
}

/// 手指直接拖动、先轻点再拖动都平移画布。鼠标先点亮对应圆环，
/// 再落指则允许接线。取消后不能把之前的高亮转给下一次触摸。
#[test]
fn touch_stacked_hover_and_cancel() -> Result<()> {
    let sample = parse(include_str!("../../../examples/stacked-reroutes.json"))?;
    for (dx, dst, expected) in [(-16.65, pos2(222., 232.), 6), (16.65, pos2(948., -142.), 4)] {
        for kind in ["tap", "hover", "other", "cancel", "pinch"] {
            let mut w = Window::new(sample.clone());
            let o = w.app.canvas.offset;
            let a = pos2(484. + dx, 120.) + o;
            let b = dst + o;
            if kind == "tap" {
                w.touch(1, Start, a);
                w.touch(1, End, a);
                for _ in 0..10 {
                    w.frame(vec![]);
                }
            } else {
                w.frame(vec![Event::PointerMoved(if kind == "other" {
                    a - vec2(2. * dx, 0.)
                } else {
                    a
                })]);
            }
            w.touch(1, Start, a);
            w.touch(1, Move, a.lerp(b, 0.5));
            if kind == "cancel" || kind == "pinch" {
                if kind == "pinch" {
                    w.touch(2, Start, b);
                    w.touch(2, End, b);
                    w.touch(1, End, b);
                } else {
                    w.touch(1, Cancel, b);
                }
                w.clean();
                w.touch(1, Start, a);
            }
            w.touch(1, Move, b);
            w.touch(1, End, b);
            if kind == "hover" {
                let routes = crate::routes::Routes::read(&w.app.doc)?;
                assert_eq!(routes.paths.last().unwrap().last(), Some(&expected));
                assert_eq!(w.app.undo.len(), 1);
            } else {
                w.clean();
                assert!(
                    (w.app.canvas.offset - o - (b - a)).length() < 0.01,
                    "{kind}"
                );
            }
        }
    }
    Ok(())
}

//! 按实际逻辑像素与 DPI 回放。用同一份网格、纹理和 CPU 独立实现逐字节核对，
//! 不截取用户画面，不输出工作流字段，也不发送推理任务。
use super::*;

/// 特意让大量行横跨条带边界。窄边、裁剪、非白纹理和微小斜率同时覆盖，
/// 水平步长接近零但不为零时，仍须逐像素累加，避免长渐变逐渐偏色。
#[test]
fn panel_gradient_rows_match_reference() {
    use egui::{Color32 as C, Mesh, TextureOptions, pos2};
    let mut c = Compare::new();
    let tex = c.ctx.load_texture(
        "panel",
        egui::ColorImage::filled([8, 8], C::from_rgba_unmultiplied(111, 253, 71, 139)),
        TextureOptions::LINEAR,
    );
    for (i, dpi) in [1., 1.25, 1.5, 2.].into_iter().enumerate() {
        for phase in 0..3 {
            c.frame([1301, 713], dpi, (i + phase) % 2, |ui| {
                let p = ui.painter();
                p.rect_filled(ui.max_rect(), 0, C::from_rgb(15, 27, 61));
                let clip = Rect::from_min_max(pos2(8., 19.), ui.max_rect().max - vec2(4., 22.));
                let mut mesh = if phase == 1 {
                    Mesh::with_texture(tex.id())
                } else {
                    Mesh::default()
                };
                let uv = if phase == 1 {
                    pos2(0.25, 0.5)
                } else {
                    egui::epaint::WHITE_UV
                };
                for band in 0..5 {
                    let y = band as f32 * 144. - 5.;
                    let left = C::from_rgba_unmultiplied(255, 126, 73, 201);
                    let right = if phase == 2 {
                        C::from_rgba_unmultiplied(254, 126, 73, 201)
                    } else {
                        left
                    };
                    let base = mesh.vertices.len() as u32;
                    for (x, y, color) in [
                        (-23., y, left),
                        (1314., y, right),
                        (0., y + 139., C::TRANSPARENT),
                    ] {
                        mesh.vertices.push(egui::epaint::Vertex {
                            pos: pos2(x, y) / dpi,
                            uv,
                            color,
                        });
                    }
                    mesh.add_triangle(base, base + 1, base + 2);
                }
                p.with_clip_rect(clip).add(mesh);
            });
            let background = c.rhs[0];
            assert!(c.rhs.iter().filter(|&&px| px != background).count() > 200_000);
        }
    }
    println!("panel_gradient frames=12 reference=exact");
}

/// 只有显式指定隔离服务和测试目录时才读本机样本。只在内存中排列输入字段，
/// 保留用户文件和原始后端。另外用仓库样本检查没有定制节点的输出面板。
#[cfg(feature = "metrics")]
#[test]
#[ignore = "隔离服务与本机工作流的只读窗口对照"]
fn panel_audio_trace() -> Result<()> {
    let mut catalog = crate::backend::catalog(&std::env::var("BETTER_CUI_TEST_SERVER")?)?;
    catalog.sort_all_objects();
    let mut source = None;
    for entry in std::fs::read_dir(std::env::var_os("BETTER_CUI_TEXT_WORKFLOWS").unwrap())? {
        let path = entry?.path();
        if path
            .extension()
            .is_some_and(|s| s.eq_ignore_ascii_case("json"))
        {
            let doc = crate::graph::load(&path)?;
            if crate::graph::list(&doc["nodes"])
                .iter()
                .any(|n| n["type"] == "MMAudioMuxToSource")
            {
                source = Some(doc);
                break;
            }
        }
    }
    let audio = source.expect("未找到本机音频样本");
    for (label, doc, modal) in [
        ("canvas", audio.clone(), false),
        ("audio", audio, true),
        (
            "small",
            crate::graph::parse(include_str!("../../examples/branch-check.json"))?,
            true,
        ),
    ] {
        let mut c = Compare::new();
        let mut app = App::new(doc, None, String::new());
        app.use_snapshot(catalog.clone())?;
        if modal {
            app.check_branches()?;
            app.expect_branches = true;
        }
        let mut samples = Vec::new();
        for frame in 0..26 {
            app.animate(frame as f32 * 0.46);
            let [_, elapsed] = c.frame([2160, 1350], 1.5, frame % 2, |ui| app.ui(ui));
            if frame >= 2 {
                samples.push(elapsed);
            }
        }
        samples.sort_by(f64::total_cmp);
        println!(
            "panel_trace scene={label} exact=26 raster_p50_ms={:.3} submitted=0",
            samples[11]
        );
        if modal {
            app.verify_probe()?;
        }
        if std::env::var_os("BETTER_CUI_RASTER_GROUPS").is_some() {
            measure_groups(&mut c, &mut app);
        }
    }
    Ok(())
}

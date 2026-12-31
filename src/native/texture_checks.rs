//! 对照发布版逐像素检查预览纹理。离线计时使用同一套顶点、裁剪、纹理与 DPI，
//! 两条路径交替先后，计入光栅阶段的清屏和纹理更新，不包含 UI 生成与窗口提交。
use super::*;
use egui::{Color32, ColorImage, TextureOptions, pos2};

/// 相邻像素刻意跨越高对比度边界。平滑渐变无法充分暴露 UV 步进或舍入误差。
fn pattern([w, h]: [usize; 2], alpha: bool) -> ColorImage {
    let pixels = (0..w * h)
        .map(|i| {
            let x = i % w;
            let y = i / w;
            Color32::from_rgba_unmultiplied(
                (x * 37 + y * 53) as u8,
                (x * 11 + y * 7) as u8,
                (x ^ y) as u8,
                if alpha { (x + y * 97) as u8 } else { 255 },
            )
        })
        .collect();
    ColorImage::new([w, h], pixels)
}

#[test]
fn texture_span_edges_and_updates() {
    let mut c = Compare::new();
    let mut texture = c
        .ctx
        .load_texture("edges", pattern([97, 63], false), TextureOptions::LINEAR);
    for i in 0..28 {
        let dpi = [1., 1.25, 1.5, 2.][i % 4];
        match i {
            4 => texture.set_partial([0, 0], pattern([41, 23], true), TextureOptions::LINEAR),
            8 => texture.set(pattern([1, 1], true), TextureOptions::LINEAR),
            10 => texture.set(pattern([1, 29], false), TextureOptions::LINEAR),
            12 => texture.set(pattern([199, 1], false), TextureOptions::LINEAR),
            14 => texture.set(pattern([137, 101], true), TextureOptions::LINEAR),
            18 => texture.set(pattern([63, 127], false), TextureOptions::NEAREST),
            20 => texture.set(pattern([127, 63], true), TextureOptions::LINEAR_REPEAT),
            22 => texture.set(pattern([53, 39], false), TextureOptions::LINEAR),
            _ => {}
        }
        c.frame([373 + i, 221], dpi, i % 2, |ui| {
            let area = ui.max_rect();
            let p = ui.painter();
            p.rect_filled(area, 0, Color32::from_rgb(73, 103, 147));
            let shift = i as f32 * 0.1937;
            let uv = Rect::from_min_max(pos2(-0.123, 0.), pos2(1.035, 1.17));
            let mut mesh = egui::Mesh::with_texture(texture.id());
            mesh.add_rect_with_uv(
                area.expand(4.33).translate(vec2(shift, -shift)),
                uv,
                if i == 25 {
                    Color32::from_white_alpha(151)
                } else {
                    Color32::WHITE
                },
            );
            // 倒序 UV 和轻微旋转可使同一行跨越多个源行。
            if i == 26 {
                for v in &mut mesh.vertices {
                    v.uv.x = 1. - v.uv.x;
                }
            }
            if i == 27 {
                mesh.vertices[0].pos.y += 17.31;
            }
            p.with_clip_rect(area.shrink(1.37)).add(mesh);
        });
    }
}

#[test]
#[ignore = "固定画面性能对照，应在独立进程运行"]
fn texture_span_trace() {
    let mut c = Compare::new();
    for (kind, src, dst, alpha) in [
        ("up", [512, 512], [1024, 1024], false),
        ("down", [1024, 1024], [541, 541], false),
        ("alpha", [640, 360], [1280, 720], true),
        ("wide", [1920, 1080], [1560, 878], false),
        ("uhd", [3840, 2160], [2064, 1161], false),
        ("portrait", [832, 1216], [864, 1263], true),
    ] {
        let texture = c
            .ctx
            .load_texture("preview", pattern(src, alpha), TextureOptions::LINEAR);
        let mut times = vec![];
        for i in 0..28 {
            let t = i as f32 * 0.67;
            let pair = c.frame(dst, 1.5, i % 2, |ui| {
                let area = ui
                    .max_rect()
                    .expand(11.5 + t.sin() * 9.)
                    .translate(vec2(t.cos() * 1.87, t.sin() * 1.92));
                ui.painter().image(
                    texture.id(),
                    area,
                    Rect::from_min_max(Pos2::ZERO, pos2(1., 1.)),
                    Color32::WHITE,
                );
            });
            if i >= 4 {
                times.push(pair[1]);
            }
        }
        times.sort_by(f64::total_cmp);
        println!(
            "texture_span kind={kind} exact=28 measured=24 p50_ms={:.4} p95_ms={:.4}",
            times[11], times[22]
        );
    }
}

/// 连续缩放、负步长和横向 UV 为常量时，都必须保留逐次相加的坐标。
/// 在每条扫描线上覆盖短尾巴，两侧画不同底色，越过裁剪边界的写入也会被检测。
#[test]
fn texture_span_clip_flip_and_repeat_pixel() {
    let mut c = Compare::new();
    for size in [[1, 1], [2, 3], [31, 7], [257, 129]] {
        let texture = c
            .ctx
            .load_texture("scanline", pattern(size, true), TextureOptions::LINEAR);
        for i in 0..64 {
            let width = 15 + i * 7;
            let (u0, u1) = [
                (0., 1.),
                (1., 0.),
                (-2., 2.),
                (0., 0.),
                (0.5, 0.5),
                (0.75, 0.1),
                (-0.25, 0.001),
                (0.99, 2.3),
            ][i % 8];
            let (v0, v1) = [(0., 1.), (0., 0.), (1., 0.), (0.5, 0.5)][(i / 8) % 4];
            c.frame([width + 19, 81], 1., i % 2, |ui| {
                let area = ui.max_rect();
                let p = ui.painter();
                p.rect_filled(area, 0, Color32::from_rgb(73, 103, 147));
                let mut mesh = egui::Mesh::with_texture(texture.id());
                mesh.add_rect_with_uv(
                    area,
                    Rect::from_min_max(pos2(u0, v0), pos2(u1, v1)),
                    Color32::WHITE,
                );
                let cut = Rect::from_min_size(pos2((i % 9) as f32, 1.), vec2(width as f32, 79.));
                p.with_clip_rect(cut).add(mesh);
            });
        }
    }
}

/// 独立串行光栅器与窗口实际使用的光栅器接收同一帧的所有网格、裁剪和纹理更新。
/// 检查真实预览节点及其周围的文字、背景和小地图，避免只测孤立的矩形贴图。
#[test]
fn texture_span_canvas_preview() -> Result<()> {
    let mut c = Compare::new();
    let mut app = preview_example(&c.ctx)?;
    for i in 0..24 {
        app.animate(i as f32 * 0.31);
        c.frame([1440, 900], 1.5, i % 2, |ui| app.ui(ui));
    }
    Ok(())
}

/// 小窗口先仅显示很小的裁剪区域，再放大到覆盖窗口，随后切回原裁剪。
/// 串行渲染会清除保留状态，重新并行时不能误用较早一帧的网格。
#[test]
fn texture_span_parallel_threshold_and_return() {
    let mut c = Compare::new();
    c.incremental = true;
    let mut texture = c.ctx.load_texture(
        "threshold",
        pattern([257, 193], false),
        TextureOptions::LINEAR,
    );
    for i in 0..8 {
        if i == 3 || i == 6 {
            texture.set_partial([67, 79], pattern([93, 51], true), TextureOptions::LINEAR);
        }
        let large = matches!(i,1..=3|5..=7);
        c.frame([511, 479], 1.25, i % 2, |ui| {
            let area = ui.max_rect();
            let clip = if large {
                area
            } else {
                Rect::from_min_size(area.min, vec2(71., 55.))
            };
            ui.painter().with_clip_rect(clip).image(
                texture.id(),
                area,
                Rect::from_min_max(Pos2::ZERO, pos2(1., 1.)),
                Color32::WHITE,
            );
        });
        if !large {
            assert!(c.drawn.is_none());
        } else if let Some(rows) = c.drawn {
            // 无线程池时允许串行回退。已分带的静止帧不应重画。
            if matches!(i, 2 | 7) {
                assert_eq!(rows, 0);
            }
            if matches!(i, 1 | 5) {
                assert_eq!(rows, 479);
            }
        }
    }
}

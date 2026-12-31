//! 图标由与画布相同的 CPU 光栅器绘制，避免依赖系统字体的符号覆盖率。
use egui::{Color32 as C, Rect, Response, Stroke, Ui, vec2};

pub(super) fn paint(ui: &Ui, response: &Response, folder: bool, active: bool) {
    let center = response.rect.left_center() + vec2(16., 0.);
    let p = ui.painter();
    let tint = if !response.enabled() {
        C::from_gray(108)
    } else if active {
        C::WHITE
    } else if folder {
        C::from_rgb(238, 192, 112)
    } else {
        C::from_rgb(126, 188, 228)
    };
    if folder {
        p.rect_filled(
            Rect::from_min_size(center + vec2(-7., -6.), vec2(7., 5.)),
            1.3,
            tint,
        );
        p.rect_filled(
            Rect::from_min_size(center + vec2(-7., -4.), vec2(14., 10.)),
            1.5,
            tint,
        );
        p.line_segment(
            [center + vec2(-6., -2.), center + vec2(6., -2.)],
            Stroke::new(1., C::from_black_alpha(46)),
        );
    } else {
        let a = center + vec2(-5., 0.);
        p.circle_filled(a, 2.2, tint);
        for y in [-4., 4.] {
            let b = center + vec2(5., y);
            p.line_segment([a, b], Stroke::new(1.4, tint));
            p.circle_filled(b, 2.2, tint);
        }
    }
}

/// 收藏按钮与打开文件共用一行，各自有独立的命中区域。用三角形拼出星形，
/// 避免把凹多边形当作凸多边形提交，也不依赖系统中是否有星号字形。
pub(super) fn star(ui: &mut Ui, on: bool, enabled: bool) -> bool {
    let r = ui
        .add_enabled(
            enabled,
            egui::Button::new("").frame(false).min_size(vec2(30., 30.)),
        )
        .on_hover_text(if on {
            "取消收藏"
        } else {
            "收藏工作流"
        });
    let center = r.rect.center();
    let color = if !enabled {
        C::from_gray(85)
    } else if on || r.hovered() {
        C::from_rgb(244, 192, 91)
    } else {
        C::from_gray(128)
    };
    let pts: Vec<_> = (0..10)
        .map(|i| {
            let a = i as f32 * std::f32::consts::PI / 5.;
            center + vec2(a.sin(), -a.cos()) * if i % 2 == 0 { 8. } else { 3.8 }
        })
        .collect();
    if on {
        for i in 0..10 {
            ui.painter().add(egui::Shape::convex_polygon(
                vec![center, pts[i], pts[(i + 1) % 10]],
                color,
                Stroke::NONE,
            ));
        }
    }
    ui.painter()
        .add(egui::Shape::closed_line(pts, Stroke::new(1.3, color)));
    r.clicked()
}

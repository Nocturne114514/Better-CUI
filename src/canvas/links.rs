//! 连线外观是窗口偏好。切换标签与子图时共用，文件、执行图和撤销栈不记录。
use super::*;
use crate::route_view::Mode;

#[derive(Clone, Copy)]
pub(crate) struct Style {
    pub visible: bool,
    pub mode: Mode,
}
impl Default for Style {
    fn default() -> Self {
        Self {
            visible: true,
            mode: Mode::Spline,
        }
    }
}
impl Style {
    /// 与原版 LinkRenderMode 的英文名一致。命令行与交互设置使用同一份状态，
    /// 真实文件巡检也可在不改工作流的情况下单独测量某种连线。
    pub fn parse(value: &str) -> anyhow::Result<Self> {
        let mode = match value {
            "spline" | "hidden" => Mode::Spline,
            "straight" => Mode::Straight,
            "linear" => Mode::Linear,
            _ => anyhow::bail!("连线模式应为 spline、linear、straight 或 hidden"),
        };
        Ok(Self {
            mode,
            visible: value != "hidden",
        })
    }
    fn id() -> egui::Id {
        egui::Id::unique("canvas-link-style")
    }
    pub fn read(ctx: &egui::Context) -> Self {
        ctx.data(|d| d.get_temp(Self::id()).unwrap_or_default())
    }
    pub(crate) fn set(self, ctx: &egui::Context) {
        ctx.data_mut(|d| d.insert_temp(Self::id(), self));
        ctx.request_repaint();
    }

    pub(crate) fn menu(ui: &mut Ui) {
        ui.menu_button("连线显示", |ui| {
            let mut style = Self::read(ui.ctx());
            if ui.checkbox(&mut style.visible, "显示画布连线").changed() {
                style.set(ui.ctx());
                ui.close();
            }
            ui.separator();
            for (mode, name) in [
                (Mode::Spline, "曲线"),
                (Mode::Linear, "斜折线"),
                (Mode::Straight, "直角线"),
            ] {
                if ui.selectable_label(style.mode == mode, name).clicked() {
                    Self {
                        mode,
                        visible: true,
                    }
                    .set(ui.ctx());
                    ui.close();
                }
            }
            ui.weak("小地图单独设置");
        });
    }
}

/// Liang–Barsky 裁剪。框与线段的一点相切也算命中，两端都在框外仍可能贯穿。
pub(super) fn interval(a: Pos2, b: Pos2, r: Rect) -> Option<(f32, f32)> {
    if !a.is_finite() || !b.is_finite() {
        return None;
    }
    let (mut lo, mut hi) = (0_f32, 1_f32);
    let d = b - a;
    for (p, q) in [
        (-d.x, a.x - r.min.x),
        (d.x, r.max.x - a.x),
        (-d.y, a.y - r.min.y),
        (d.y, r.max.y - a.y),
    ] {
        if p == 0. {
            if q < 0. {
                return None;
            }
        } else {
            if p < 0. {
                lo = lo.max(q / p);
            } else {
                hi = hi.min(q / p);
            }
            if lo > hi {
                return None;
            }
        }
    }
    Some((lo, hi))
}

/// 点到闭线段的距离，保留原有 6 逻辑点热区和极短段保护。
pub(crate) fn near(a: Pos2, b: Pos2, cursor: Pos2) -> bool {
    let d = b - a;
    let t = ((cursor - a).dot(d) / d.length_sq().max(0.000001)).clamp(0., 1.);
    (a + d * t).distance_sq(cursor) <= 36.
}

/// 折线和框选共用交点区间。端帽及抗锯齿需要留在视口外；多段相连时保留
/// 内部原始顶点，不能逐段提交，否则拐角会重复混色或断裂。
pub(super) fn draw(p: &Painter, path: Vec<Pos2>, width: f32, color: C) {
    if path.len() < 2 {
        return;
    }
    let view = p.clip_rect().expand(2. * width + 4. / p.pixels_per_point());
    let emit = |points: Vec<Pos2>| {
        if points.len() > 1 {
            p.add(egui::Shape::line(points, (width, color)));
        }
    };
    if view.expand(128.).contains_rect(Rect::from_points(&path)) {
        emit(path);
        return;
    }
    let mut visible = Vec::with_capacity(path.len());
    for pair in path.windows(2) {
        let (a, b) = (pair[0], pair[1]);
        if let Some((lo, hi)) = interval(a, b, view) {
            if visible.is_empty() {
                visible.push(if lo == 0. { a } else { a.lerp(b, lo) });
            }
            let end = if hi == 1. { b } else { a.lerp(b, hi) };
            if visible.last() != Some(&end) {
                visible.push(end);
            }
            if hi == 1. {
                continue;
            }
        }
        emit(std::mem::take(&mut visible));
    }
    emit(visible);
}

/// 连接两个可见片段会伪造一条垂直线，拆开内部拐角又会重复混色。
/// 在提交图元时检查这两种错误，避免它们被最终的像素裁剪掩盖。
#[test]
fn long_crossings_polyline_reentry() {
    let ctx = egui::Context::default();
    let view = Rect::from_min_max(pos2(20., 20.), pos2(700., 500.));
    let input = egui::RawInput {
        screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(800., 600.))),
        ..Default::default()
    };
    let mut out = ctx.run_ui(input, |ui| {
        let p = ui.painter_at(view);
        draw(
            &p,
            vec![
                pos2(-21000., 60.),
                pos2(80., 60.),
                pos2(80., 80.),
                pos2(24000., 80.),
                pos2(24000., 260.),
                pos2(-22000., 260.),
            ],
            2.,
            C::WHITE,
        );
    });
    out.textures_delta.clear();
    let paths = out
        .shapes
        .into_iter()
        .filter_map(|s| match s.shape {
            egui::Shape::Path(path) => Some(path.points),
            _ => None,
        })
        .collect::<Vec<_>>();
    assert_eq!(paths.len(), 2);
    assert_eq!(&paths[0][1..3], &[pos2(80., 60.), pos2(80., 80.)]);
    assert_eq!((paths[0].len(), paths[1].len()), (4, 2));
    assert!(paths.iter().flatten().all(|&p| view.expand(9.).contains(p)));
    assert!(paths[0][0].x < 20. && paths[0][3].x > 700.);
    assert!(paths[1][0].x > 700. && paths[1][1].x < 20.);
    assert!(paths[1].iter().all(|p| p.y == 260.));
}

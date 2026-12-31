//! 长连线用屏幕误差控制细分。只拆分实际穿过视口的部分，避免某一条边的
//! 两端相隔数万像素时，让整个图层改走大网格分块路径。输入的控制点从不改写。
use super::*;
use egui::epaint::CubicBezierShape;

type Cubic = [Pos2; 4];

/// de Casteljau 对半细分，两片共用完全相同的端点。与按屏幕距离等分相比，
/// 接近直线的中段只需少量顶点，端口转弯和反向折返处仍有足够多的采样点。
fn halves([a, b, c, d]: Cubic) -> (Cubic, Cubic) {
    let ab = a.lerp(b, 0.5);
    let bc = b.lerp(c, 0.5);
    let cd = c.lerp(d, 0.5);
    let left = ab.lerp(bc, 0.5);
    let right = bc.lerp(cd, 0.5);
    let mid = left.lerp(right, 0.5);
    ([a, ab, left, mid], [mid, right, cd, d])
}

/// 两控制点到弦的有向距离，乘各自 Bernstein 权重后相加即为曲线到弦的
/// 有向距离。二者权重和不超过 3/4。投影也必须在弦上，否则不能省掉折返点。
#[inline]
fn flat([a, b, c, d]: Cubic, limit_sq: f32) -> bool {
    let chord = d - a;
    let len = chord.length_sq();
    if len == 0. {
        return a.distance_sq(b).max(a.distance_sq(c)) <= limit_sq;
    }
    let x = b - a;
    let y = c - a;
    let normal = chord.rot90();
    let deviation = x.dot(normal).abs().max(y.dot(normal).abs());
    if deviation * deviation > len * limit_sq {
        return false;
    }
    let u = x.dot(chord);
    let v = y.dot(chord);
    u >= 0. && v >= 0. && u <= len && v <= len
}

struct Trace<F> {
    view: Rect,
    limit_sq: f32,
    path: Vec<Pos2>,
    emit: F,
}

impl<F: FnMut(Vec<Pos2>)> Trace<F> {
    fn finish(&mut self) {
        if self.path.len() > 1 {
            (self.emit)(std::mem::take(&mut self.path));
        } else {
            self.path.clear();
        }
    }

    fn append(&mut self, points: Cubic, inside: bool, depth: u8) {
        let mut contained = inside;
        let mut near = true;
        if !inside {
            let hull = Rect::from_points(&points);
            if !self.view.intersects(hull) {
                // 一条三次曲线可以离开视口又折回，断开两段避免画出虚假的跨屏直线。
                self.finish();
                return;
            }
            contained = self.view.contains_rect(hull);
            near = contained || hull.size().max_elem() <= 128.;
        }
        // 两端都在屏外的斜直线也应先切短。深度上限防止过大坐标反复舍入而不收敛。
        if depth == 0 || (near && flat(points, self.limit_sq)) {
            if self.path.is_empty() {
                self.path.push(points[0]);
            }
            if self.path.last() != Some(&points[3]) {
                self.path.push(points[3]);
            }
            return;
        }
        let (first, last) = halves(points);
        self.append(first, contained, depth - 1);
        self.append(last, contained, depth - 1);
    }
}

pub(super) fn trace(points: Cubic, view: Rect, tolerance: f32, emit: impl FnMut(Vec<Pos2>)) {
    if !points.iter().all(|p| p.is_finite()) {
        return;
    }
    let mut trace = Trace {
        view,
        limit_sq: (tolerance * (4. / 3.)).powi(2),
        path: Vec::with_capacity(48),
        emit,
    };
    trace.append(points, false, 22);
    trace.finish();
}

/// 右键拾取只关心光标附近 6 个逻辑点。仍按同一组三次曲线控制点细分，
/// 保留额外的误差余量，避免整条贯穿画布的长线为一次点击分配远端点列。
pub(crate) fn hit(points: Cubic, cursor: Pos2) -> bool {
    let view = Rect::from_center_size(cursor, vec2(13., 13.));
    let mut found = false;
    trace(points, view, 0.1, |path| {
        found |= path
            .windows(2)
            .any(|p| super::links::near(p[0], p[1], cursor));
    });
    found
}

pub(super) fn draw(p: &Painter, spline: CubicBezierShape, width: f32) {
    let range = Rect::from_points(&spline.points).size().max_elem();
    if range < 250. {
        p.add(spline);
        return;
    }
    let dpi = p.pixels_per_point();
    // 缩略视图沿用短曲线的物理像素上限。近景粗线收紧到 0.2 像素。
    // 端帽、新切口以及抗锯齿边缘需完全在屏幕外，避免滚动时露出断面。
    let tolerance = if width <= 1. { 0.38 } else { 0.19 } / dpi;
    let view = p.clip_rect().expand(width * 2. + 4. / dpi);
    trace(spline.points, view, tolerance, |path| {
        p.add(egui::Shape::line(path, spline.stroke.clone()));
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    fn distance(p: Pos2, a: Pos2, b: Pos2) -> f32 {
        let v = b - a;
        let t = ((p - a).dot(v) / v.length_sq()).clamp(0., 1.);
        (a + v * t).distance(p)
    }

    /// 独立采样三次曲线，验证屏幕空间误差。折返、控制柄跨屏、两端重合和
    /// 三次穿越视口都要覆盖，特别是不能把两段不相邻的可见曲线连成一条。
    #[test]
    fn long_crossings_analytic_distance() {
        let v = Rect::from_min_max(pos2(0., 0.), pos2(800., 600.));
        let cases = [
            [
                pos2(-10000., 30.),
                pos2(-5000., 30.),
                pos2(5800., 570.),
                pos2(10800., 570.),
            ],
            [
                pos2(700., 520.),
                pos2(950., 520.),
                pos2(-260., 80.),
                pos2(60., 80.),
            ],
            [
                pos2(420., 300.),
                pos2(720., -450.),
                pos2(-90., 810.),
                pos2(420., 300.),
            ],
            [
                pos2(420., -4500.),
                pos2(3000., -4500.),
                pos2(-2160., 5100.),
                pos2(420., 5100.),
            ],
            [
                pos2(300., 180.),
                pos2(730., 180.),
                pos2(-200., 180.),
                pos2(350., 180.),
            ],
            [
                pos2(400., 40.),
                pos2(5000., 210.),
                pos2(-4200., 380.),
                pos2(400., 560.),
            ],
        ];
        let mut peak = 0_f32;
        let mut count = 0;
        for dpi in [1., 1.25, 1.5, 2., 2.5] {
            for tolerance in [0.38, 0.19] {
                for (i, points) in cases.into_iter().enumerate() {
                    let mut paths = Vec::new();
                    trace(points, v.expand(12.), tolerance / dpi, |path| {
                        paths.push(path)
                    });
                    assert!(!paths.is_empty());
                    if i == 5 {
                        assert_eq!(paths.len(), 3);
                        assert!(hit(points, pos2(400., 300.)));
                        assert!(!hit(points, pos2(400., 150.)));
                    }
                    let cubic = CubicBezierShape::from_points_stroke(
                        points,
                        false,
                        C::TRANSPARENT,
                        (1., C::WHITE),
                    );
                    let mut hits = 0;
                    for j in 0..=4096 {
                        let p = cubic.sample(j as f32 / 4096.);
                        if v.contains(p) {
                            let err = paths
                                .iter()
                                .flat_map(|path| path.windows(2))
                                .map(|ab| distance(p, ab[0], ab[1]))
                                .fold(f32::INFINITY, f32::min)
                                * dpi;
                            assert!(err <= tolerance + 0.008, "case={i} dpi={dpi} error={err}");
                            peak = peak.max(err);
                            hits += 1;
                        }
                    }
                    assert!(hits > 0);
                    count += hits;
                    // 点列中不存在退化小段，且离屏部分不会触发大网格保护。
                    for path in paths {
                        assert!(path.windows(2).all(|p| p[0] != p[1]));
                        assert!(path.iter().all(|p| v.expand(141.).contains(*p)));
                    }
                }
            }
        }
        println!("long_crossings analytic_samples={count} max_distance_px={peak:.5} reentry=3");
    }
}

//! CreateBoundingBoxes 使用图像像素坐标，执行端另把它换算成 0..1000 的布局表。
//! 节点内小画布与放大编辑页共用变换、拾取、吸附和提交算法，不把屏幕坐标写入文件。
use crate::graph::*;
use anyhow::{Context, Result, ensure};
use egui::{Align2, Color32 as C, FontId, Painter, Pos2, Rect, StrokeKind, Vec2, pos2, vec2};
use serde_json::{Value as V, json};

pub mod sources;

pub const CLASS: &str = "CreateBoundingBoxes";
const LIMIT: usize = 2048;
const COLORS: [C; 5] = [
    C::from_rgb(100, 196, 255),
    C::from_rgb(251, 182, 89),
    C::from_rgb(104, 217, 176),
    C::from_rgb(212, 157, 253),
    C::from_rgb(252, 135, 151),
];

pub fn tint(i: usize) -> C {
    COLORS[i % COLORS.len()]
}

/// 未知版本仍走通用参数编辑器。内部 last_incoming 是后端判断上游变化的依据，
/// 修改布局不能顺带重置它或把它当作第二张可绘制画布。
pub fn known(n: &V) -> bool {
    let v = list(&n["widgets_values"]);
    n["type"] == CLASS
        && (3..=4).contains(&v.len())
        && v[2].is_array()
        && (v.len() == 3 || v[3].is_array())
}

pub fn dimensions(n: &V) -> Option<Vec2> {
    if !known(n) {
        return None;
    }
    let v = &n["widgets_values"];
    let size = vec2(num(&v[0]), num(&v[1]));
    (size.is_finite() && size.min_elem() >= 1. && size.max_elem() <= 16384. && size.round() == size)
        .then_some(size)
}

pub fn check(n: &V) -> Result<Vec2> {
    let size = dimensions(n).context("需要原版像素宽高和边界框数组")?;
    ensure!(
        !list(&n["inputs"]).iter().any(|p| !p["link"].is_null()
            && matches!(text(&p["name"]), "width" | "height" | "editor_state")),
        "宽高或布局由上游驱动，无法确定编辑坐标"
    );
    let items = list(&n["widgets_values"][2]);
    ensure!(items.len() <= LIMIT, "边界框数量超过编辑上限");
    for b in items {
        ensure!(bounds(b).is_some(), "缺少有效的 x、y、width 或 height");
        let m = &b["metadata"];
        ensure!(m.is_null() || m.is_object(), "无法编辑此框的元数据");
        for k in ["text", "desc", "type"] {
            ensure!(m[k].is_null() || m[k].is_string(), "边界框文字字段无效");
        }
        ensure!(
            m["palette"].is_null() || m["palette"].is_array(),
            "边界框调色板无效"
        );
    }
    Ok(size)
}

pub fn bounds(b: &V) -> Option<Rect> {
    let get = |k: &str| {
        b[k].as_f64()
            .map(|v| v as f32)
            .filter(|v| v.is_finite() && v.abs() <= 1e7)
    };
    let r = Rect::from_min_size(
        pos2(get("x")?, get("y")?),
        vec2(get("width")?, get("height")?),
    );
    r.is_positive().then_some(r)
}

pub fn set_bounds(b: &mut V, r: Rect) {
    for (key, f) in [
        ("x", r.min.x),
        ("y", r.min.y),
        ("width", r.width()),
        ("height", r.height()),
    ] {
        b[key] = json!(f.round() as i32);
    }
}

pub fn fit(area: Rect, size: Vec2) -> Rect {
    Rect::from_center_size(area.center(), size * (area.size() / size).min_elem())
}

fn project(frame: Rect, size: Vec2, r: Rect) -> Rect {
    let at = |p: Pos2| frame.min + p.to_vec2() / size * frame.size();
    Rect::from_min_max(at(r.min), at(r.max))
}

fn spacing(size: Vec2) -> Vec2 {
    (size / 64.).ceil().max(Vec2::splat(32.))
}

/// 捕获按下时的坐标和边，后续每帧从同一起点推算，避免多帧舍入造成漂移。
/// axis 为 -1 / 0 / 1 对应近边、不动、远边。两轴都为零则移动整框。
#[derive(Clone, Copy)]
pub struct Hold {
    pub index: usize,
    pub target: Option<usize>,
    frame: Rect,
    size: Vec2,
    start: Pos2,
    original: Rect,
    axis: [i8; 2],
}

fn hit_edges(frame: Rect, size: Vec2, p: Pos2, rect: Rect) -> Option<[i8; 2]> {
    let r = project(frame, size, rect);
    let margin = 6.;
    if !r.expand(margin).contains(p) {
        return None;
    }
    let edge = |a: f32, b: f32, v: f32| {
        if (v - a).abs() < margin {
            -1
        } else if (v - b).abs() < margin {
            1
        } else {
            0
        }
    };
    Some([
        edge(r.left(), r.right(), p.x),
        edge(r.top(), r.bottom(), p.y),
    ])
}
impl Hold {
    pub fn begin(
        index: usize,
        n: &V,
        frame: Rect,
        p: Pos2,
        selected: Option<usize>,
        cycle: bool,
    ) -> Option<Self> {
        let size = dimensions(n)?;
        let mut hold = Self::region(frame, size, p, None)?;
        hold.index = index;
        let items = list(&n["widgets_values"][2]);
        let mut first = None;
        let mut after_selected = false;
        for (i, b) in items.iter().take(LIMIT).enumerate() {
            let Some(rect) = bounds(b) else { continue };
            let Some(axis) = hit_edges(frame, size, p, rect) else {
                continue;
            };
            let hit = (i, rect, axis);
            if Some(i) == selected && !cycle {
                first = Some(hit);
                break;
            }
            if after_selected {
                first = Some(hit);
                break;
            }
            first.get_or_insert(hit);
            after_selected = cycle && Some(i) == selected;
        }
        if let Some((i, r, axis)) = first {
            hold.target = Some(i);
            hold.original = r;
            hold.axis = axis;
        }
        Some(hold)
    }
    /// 视频裁剪也使用屏幕上固定的六点拾取距离，无需构造临时布局节点。
    pub fn region(frame: Rect, size: Vec2, p: Pos2, rect: Option<Rect>) -> Option<Self> {
        if !frame.is_positive() || !frame.contains(p) {
            return None;
        }
        let index = 0;
        let start = ((p - frame.min) / frame.size() * size).to_pos2();
        let mut hold = Self {
            index,
            target: None,
            frame,
            size,
            start,
            original: Rect::from_min_max(start, start),
            axis: [1, 1],
        };
        if let Some(r) = rect
            && let Some(axis) = hit_edges(frame, size, p, r)
        {
            hold.axis = axis;
            hold.original = r;
            hold.target = Some(0);
        }
        Some(hold)
    }

    pub fn preview(self, p: Pos2, snap: bool) -> Rect {
        let delta = ((p - self.frame.min) / self.frame.size()).clamp(Vec2::ZERO, Vec2::splat(1.))
            * self.size
            - self.start.to_vec2();
        let step = spacing(self.size);
        let quantize = |p: Pos2| {
            let mut v = p.to_vec2();
            if snap {
                v = (v / step).round() * step
            }
            v.clamp(Vec2::ZERO, self.size).to_pos2()
        };
        let mut r = self.original;
        if self.axis == [0, 0] {
            let at = quantize(r.min + delta).min((self.size - r.size()).max(Vec2::ZERO).to_pos2());
            return Rect::from_min_size(at, r.size().min(self.size));
        }
        for a in 0..2 {
            match self.axis[a] {
                -1 => r.min[a] += delta[a],
                1 => r.max[a] += delta[a],
                _ => (),
            }
        }
        let (near, far) = (quantize(r.min), quantize(r.max));
        for a in 0..2 {
            if self.axis[a] == -1 || self.target.is_none() {
                r.min[a] = near[a]
            }
            if self.axis[a] == 1 {
                r.max[a] = far[a]
            }
        }
        Rect::from_two_pos(r.min, r.max)
    }

    /// 释放时一次提交。保留未知元数据；对很小的误触放弃手势，避免无意删除原框。
    pub fn finish(self, n: &mut V, p: Pos2, snap: bool) -> Result<Option<usize>> {
        ensure!(check(n)? == self.size, "拖动期间布局尺寸已变化");
        let r = self.preview(p, snap);
        if !r.is_finite() || (r.size() / self.size).min_elem() < 0.005 || r.size().min_elem() < 1. {
            return Ok(self.target);
        }
        let items = n["widgets_values"][2].as_array_mut().unwrap();
        let i = if let Some(i) = self.target {
            ensure!(
                items.get(i).and_then(bounds) == Some(self.original),
                "原框已变化，请重试"
            );
            i
        } else {
            ensure!(items.len() < LIMIT, "边界框过多");
            items.push(json!({"metadata":{"type":"obj","text":"","desc":"","palette":[]}}));
            items.len() - 1
        };
        set_bounds(&mut items[i], r);
        Ok(Some(i))
    }
}

/// 全部使用 egui 图元，坐标在栅格化前裁剪。缩小时跳过点阵和文字，长描述只画开头。
pub fn paint(
    p: &Painter,
    n: &V,
    frame: Rect,
    selected: Option<usize>,
    draft: Option<(Option<usize>, Rect)>,
    grid: bool,
    background: Option<egui::TextureId>,
) {
    let Some(size) = dimensions(n) else { return };
    let clip = p.with_clip_rect(p.clip_rect().intersect(frame));
    clip.rect_filled(frame, 3., C::from_rgb(17, 22, 31));
    if let Some(tex) = background {
        // 原版用深色遮罩压低背景亮度，避免图片遮蔽选中框和网格。
        clip.image(
            tex,
            frame,
            Rect::from_min_max(Pos2::ZERO, pos2(1., 1.)),
            C::WHITE,
        );
        clip.rect_filled(frame, 0., C::from_black_alpha(191));
    }
    clip.rect_stroke(
        frame,
        3.,
        (1., C::from_rgb(68, 81, 103)),
        StrokeKind::Inside,
    );
    let step = spacing(size) / size * frame.size();
    if grid && step.min_elem() > 9. {
        for x in 1..=64 {
            if step.x * x as f32 >= frame.width() {
                break;
            }
            for y in 1..=64 {
                if step.y * y as f32 >= frame.height() {
                    break;
                }
                let a = frame.min + step * vec2(x as f32, y as f32);
                clip.rect_filled(
                    Rect::from_center_size(a, Vec2::splat(1.5)),
                    0.,
                    C::from_gray(77),
                );
            }
        }
    }
    let items = list(&n["widgets_values"][2]);
    let active = draft.map(|(i, _)| i.unwrap_or(items.len())).or(selected);
    let draw = |idx: usize, r: Rect| {
        let rect = project(frame, size, r);
        let c = tint(idx);
        let chosen = active == Some(idx);
        if !rect.is_positive() || !clip.clip_rect().intersects(rect) {
            return;
        }
        clip.rect_filled(rect, 2., c.gamma_multiply(if chosen { 0.19 } else { 0.09 }));
        clip.rect_stroke(
            rect,
            2.,
            (if chosen { 2. } else { 1.3 }, c),
            StrokeKind::Inside,
        );
        if frame.width() > 85. && rect.width() > 20. && rect.height() > 16. {
            let body = clip.with_clip_rect(clip.clip_rect().intersect(rect));
            let tag = Rect::from_min_size(rect.min, vec2(27., 18.));
            body.rect_filled(tag, 1., c);
            body.text(
                tag.center(),
                Align2::CENTER_CENTER,
                format!("{:02}", idx + 1),
                FontId::proportional(12.),
                C::BLACK,
            );
            if let Some(b) = items.get(idx)
                && rect.width() > 64.
                && rect.height() > 33.
            {
                let m = &b["metadata"];
                let s = if m["type"] == "text" {
                    text(&m["text"])
                } else {
                    text(&m["desc"])
                };
                body.text(
                    rect.center(),
                    Align2::CENTER_CENTER,
                    s.lines()
                        .next()
                        .unwrap_or("")
                        .chars()
                        .take(48)
                        .collect::<String>(),
                    FontId::proportional(14.),
                    C::WHITE,
                );
                for (j, swatch) in list(&m["palette"]).iter().take(5).enumerate() {
                    if let Ok(color) = C::from_hex(text(swatch)) {
                        body.circle_filled(
                            rect.left_bottom() + vec2(11. + 15. * j as f32, -11.),
                            5.,
                            color,
                        );
                    }
                }
            }
        }
        if chosen {
            for a in [
                rect.left_top(),
                rect.right_top(),
                rect.left_bottom(),
                rect.right_bottom(),
                rect.center_top(),
                rect.center_bottom(),
                rect.left_center(),
                rect.right_center(),
            ] {
                clip.rect_filled(Rect::from_center_size(a, Vec2::splat(6.)), 1., c);
            }
        }
    };
    for (i, b) in items.iter().take(LIMIT).enumerate() {
        if Some(i) != active
            && let Some(r) = bounds(b)
        {
            draw(i, r)
        }
    }
    if let Some(i) = active
        && let Some(r) = draft
            .map(|(_, r)| r)
            .or_else(|| items.get(i).and_then(bounds))
    {
        draw(i, r)
    }
}

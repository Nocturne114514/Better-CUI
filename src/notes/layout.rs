//! 使用与画布相同的字体和 CPU 光栅器。文字尺寸、裁剪、链接命中都取自同一份 Galley。
//! 保存滚动距离时使用世界坐标，缩放后不把屏幕像素误当作新的阅读位置。
use super::*;
use egui::{
    Align2, Color32 as C, FontFamily, FontId, Painter, Pos2, Rect, Stroke, StrokeKind, TextFormat,
    pos2,
    text::{Galley, LayoutJob},
    vec2,
};
use std::ops::Range;

const FG: C = C::from_rgb(233, 235, 241);
const DIM: C = C::from_rgb(194, 202, 218);
const ACCENT: C = C::from_rgb(139, 198, 255);
const CODE: C = C::from_rgb(147, 222, 199);

struct Cell {
    galley: Arc<Galley>,
    links: Vec<(Range<usize>, Arc<str>)>,
}

impl Cell {
    fn new(
        p: &Painter,
        runs: &[Run],
        kind: Kind,
        width: f32,
        zoom: f32,
        bold: &FontFamily,
    ) -> Self {
        let mut job = LayoutJob::default();
        job.wrap.max_width = width.max(1.);
        let mut links = vec![];
        let mut cursor = 0;
        for run in runs {
            let style = &run.style;
            let strong = style.bold || matches!(kind, Kind::Heading(_) | Kind::Table(true));
            let code = style.code || kind == Kind::Code;
            let family = if code {
                FontFamily::Monospace
            } else if strong {
                bold.clone()
            } else {
                FontFamily::Proportional
            };
            let size = match kind {
                Kind::Heading(1) => 23.,
                Kind::Heading(2) => 20.,
                Kind::Heading(_) => 16.,
                _ if code => 13.,
                _ => 14.,
            };
            let color = if style.link.is_some() {
                ACCENT
            } else if code {
                CODE
            } else if strong {
                C::WHITE
            } else {
                FG
            };
            let font_size = (size * zoom).round().clamp(5., 64.);
            let fmt = TextFormat {
                font_id: FontId::new(font_size, family),
                color,
                italics: style.em,
                background: if style.code {
                    C::from_black_alpha(115)
                } else {
                    C::TRANSPARENT
                },
                line_height: Some(font_size * 1.42),
                underline: if style.link.is_some() {
                    Stroke::new(zoom, ACCENT)
                } else {
                    Stroke::NONE
                },
                strikethrough: if style.strike {
                    Stroke::new(zoom, DIM)
                } else {
                    Stroke::NONE
                },
                ..Default::default()
            };
            let end = cursor + run.text.chars().count();
            if let Some(url) = &style.link {
                links.push((cursor..end, url.clone()));
            }
            cursor = end;
            job.append(&run.text, 0., fmt);
        }
        Self {
            galley: p.layout_job(job),
            links,
        }
    }
    /// 点击只命中实际文字。直接按最近的插入点判断，会把换行后的整片空白误作链接。
    fn link_at(&self, pos: Pos2) -> Option<Arc<str>> {
        if self.links.is_empty() {
            return None;
        }
        let mut start = 0;
        for row in &self.galley.rows {
            if row.rect().contains(pos) {
                let idx = row.glyphs.iter().position(|g| {
                    let x = pos.x - row.pos.x;
                    x >= g.pos.x && x < g.max_x()
                })? + start;
                return self
                    .links
                    .iter()
                    .find(|(range, _)| range.contains(&idx))
                    .map(|(_, link)| link.clone());
            }
            start += row.glyphs.len() + usize::from(row.ends_with_newline);
        }
        None
    }
}

impl Document {
    /// 先测量每行，确定最大滚动范围后再绘制，以免改短文本时残留空白页。
    /// 仅当前帧持有排版结果，字体纹理或显示器 DPI 改变后由 egui 的字体缓存更新。
    pub fn paint(
        &self,
        p: &Painter,
        area: Rect,
        z: f32,
        offset: &mut f32,
        mouse: Pos2,
    ) -> (bool, Option<Arc<str>>) {
        let p = p.with_clip_rect(area);
        let mut bold = FontFamily::Name("note-bold".into());
        if !p.fonts(|f| f.definitions().families.contains_key(&bold)) {
            bold = FontFamily::Proportional;
        }
        let mut rows = Vec::new();
        let mut y = 0.;
        for block in &self.blocks {
            let table = matches!(block.kind, Kind::Table(_));
            let indent = (block.depth.min(6) as f32 * 21. + block.quote.min(3) as f32 * 12.) * z;
            let left = indent.min(area.width() * 0.55);
            let width = (area.width() - left - 7. * z).max(z);
            let pad = if table || block.kind == Kind::Code {
                5. * z
            } else {
                0.
            };
            let column = width / block.cells.len().max(1) as f32;
            let mut height = if block.kind == Kind::Rule {
                8. * z
            } else {
                18. * z
            };
            let mut cells = vec![];
            for runs in &block.cells {
                let cell = Cell::new(&p, runs, block.kind, column - 2. * pad, z, &bold);
                height = height.max(cell.galley.size().y);
                cells.push(cell);
            }
            height += 2. * pad;
            let rect = Rect::from_min_size(
                pos2(area.left() + left, area.top() + y),
                vec2(width, height),
            );
            rows.push((block, rect, cells, pad, column));
            y += height
                + if table {
                    0.
                } else if block.depth > 0 {
                    3. * z
                } else {
                    7. * z
                };
        }
        let overflow = (y - area.height() - 3. * z).max(0.);
        *offset = offset.clamp(0., overflow / z);
        let scroll = *offset * z;
        let mut link = None;
        for (b, rect, cells, pad, column) in rows {
            let rect = rect.translate(vec2(0., -scroll));
            if !rect.intersects(p.clip_rect()) {
                continue;
            }
            if b.quote > 0 {
                p.line_segment(
                    [
                        pos2(area.left() + 2. * z, rect.top()),
                        pos2(area.left() + 2. * z, rect.bottom()),
                    ],
                    (3. * z, ACCENT),
                );
            }
            if let Some(marker) = &b.bullet {
                let center = rect.left_top() + vec2(-11., 10.) * z;
                // 系统中文字体不一定带两个不同的勾选字符，用几何图形保证状态可辨。
                match marker.as_str() {
                    "☑" | "☐" => {
                        let done = marker == "☑";
                        let color = if done { CODE } else { DIM };
                        let check = Rect::from_center_size(center, vec2(11., 11.) * z);
                        p.rect_stroke(check, 2. * z, (1.25 * z, color), StrokeKind::Inside);
                        if done {
                            p.line_segment(
                                [center + vec2(-3., 0.) * z, center + vec2(-1., 2.) * z],
                                (1.6 * z, color),
                            );
                            p.line_segment(
                                [center + vec2(-1., 2.) * z, center + vec2(3., -2.) * z],
                                (1.6 * z, color),
                            );
                        }
                    }
                    "•" => {
                        p.circle_filled(center, 2.4 * z, ACCENT);
                    }
                    _ => {
                        p.text(
                            center + vec2(6., 0.) * z,
                            Align2::RIGHT_CENTER,
                            marker,
                            crate::canvas::zoom_font(14. * z, p.pixels_per_point()),
                            ACCENT,
                        );
                    }
                }
            }
            match b.kind {
                Kind::Code => {
                    p.rect_filled(rect, 4. * z, C::from_black_alpha(96));
                }
                Kind::Table(true) => {
                    p.rect_filled(rect, 0, C::from_white_alpha(22));
                }
                Kind::Rule => {
                    p.line_segment(
                        [rect.left_center(), rect.right_center()],
                        (1., C::from_gray(103)),
                    );
                }
                _ => {}
            }
            for (i, cell) in cells.into_iter().enumerate() {
                let bounds = Rect::from_min_size(
                    rect.min + vec2(i as f32 * column, 0.),
                    vec2(column, rect.height()),
                );
                if matches!(b.kind, Kind::Table(_)) {
                    p.rect_stroke(
                        bounds,
                        0,
                        (0.7, C::from_white_alpha(53)),
                        StrokeKind::Inside,
                    );
                }
                let at = bounds.min + vec2(pad, pad);
                if area.contains(mouse) && bounds.contains(mouse) {
                    link = cell.link_at((mouse - at).to_pos2());
                }
                p.with_clip_rect(bounds).galley(at, cell.galley, FG);
            }
        }
        if overflow > 0. {
            let size = (area.height().powi(2) / (area.height() + overflow))
                .clamp(0., area.height())
                .max((12. * z).min(area.height()));
            let top = area.top() + (area.height() - size) * scroll / overflow;
            let bar = Rect::from_min_size(pos2(area.right() - 3. * z, top), vec2(3. * z, size));
            p.rect_filled(bar, 2., C::from_white_alpha(115));
        }
        (overflow > 0., link)
    }
}

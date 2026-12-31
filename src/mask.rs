//! 非破坏式遮罩编辑。原图为未预乘的 RGBA，遮罩像素遵循 ComfyUI 的
//! MASK 语义（255 表示选中）。显示层只用于预览，永远不参与最终 PNG 编码。
mod demo;
mod layers;
mod orientation;
mod paint;
use orientation::Orientation;
mod ui;
use crate::{backend, graph::text};
use anyhow::{Context, Result, ensure};
use egui::{Color32 as C, ColorImage, Pos2, pos2};
use image::{ImageDecoder, RgbaImage};
use serde_json::{Value as V, json};
use std::{
    collections::BTreeMap,
    io::{Cursor, Write},
    path::Path,
    sync::Arc,
};
pub(crate) use ui::BrushOutline;
pub use ui::{Action, Editor};

/// 同时支持数组控件和以字段名存储参数的扩展工作流。
pub fn filename(n: &V) -> &str {
    let v = &n["widgets_values"];
    if v.is_object() {
        text(&v["image"])
    } else {
        text(&v[0])
    }
}
pub(crate) fn descriptor(name: &str) -> Result<V> {
    let mut name = name.trim();
    let mut kind = "input";
    for typ in ["input", "temp", "output"] {
        if let Some(stem) = name.strip_suffix(&format!("[{typ}]")) {
            kind = typ;
            name = stem.trim_end();
            break;
        }
    }
    let normalized = name.replace('\\', "/");
    ensure!(
        !normalized
            .split('/')
            .any(|s| s.is_empty() || s == "." || s == ".." || s.contains(':')),
        "请选择后端目录内的图片"
    );
    let (subfolder, filename) = normalized.rsplit_once('/').unwrap_or(("", &normalized));
    Ok(json!({"type":kind,"filename":filename,"subfolder":subfolder}))
}
pub fn download(base: &str, node: &V) -> Result<RgbaImage> {
    fetch(base, filename(node))
}
pub fn fetch(base: &str, name: &str) -> Result<RgbaImage> {
    let url = backend::image_url(base, &descriptor(name)?)?;
    let bytes = backend::http()
        .get(url.as_str())
        .call()?
        .body_mut()
        .with_config()
        .limit(64 << 20)
        .read_to_vec()?;
    decode(&bytes)
}
pub fn local(path: &Path) -> Result<RgbaImage> {
    ensure!(
        std::fs::metadata(path)?.len() <= 64 << 20,
        "文件大于 64 MiB"
    );
    decode(&std::fs::read(path)?)
}
/// 限制解码前检查像素数，避免原图、显示缓存、撤销栈同时驻留时耗尽内存。
fn decode(bytes: &[u8]) -> Result<RgbaImage> {
    let reader = image::ImageReader::new(Cursor::new(bytes)).with_guessed_format()?;
    let mut decoder = reader.into_decoder()?;
    let (w, h) = decoder.dimensions();
    ensure!(
        w > 0
            && h > 0
            && w <= 16384
            && h <= 16384
            && u64::from(w) * u64::from(h) <= 24 * 1024 * 1024,
        "仅支持边长不超过 16384、总像素不超过 24 Mi 的静态图片"
    );
    let orientation = decoder.orientation()?;
    let mut img = image::DynamicImage::from_decoder(decoder)?;
    img.apply_orientation(orientation);
    Ok(img.into_rgba8())
}

#[derive(Clone)]
pub struct Export {
    source: Arc<RgbaImage>,
    mask: Vec<u8>,
    paint: paint::Tiles,
}
impl Export {
    /// 每次生成独立副本。涂抹过的 RGB 仍可在下一次编辑时完整恢复。
    pub fn png(&self) -> Result<Vec<u8>> {
        self.encode(layers::Output::Composite)
    }
    pub fn save(&self, path: &Path) -> Result<()> {
        ensure!(
            path.extension()
                .is_some_and(|x| x.eq_ignore_ascii_case("png")),
            "请选择 .png 文件"
        );
        let mut tmp = tempfile::NamedTempFile::new_in(path.parent().context("缺少输出目录")?)?;
        tmp.write_all(&self.png()?)?;
        tmp.as_file().sync_all()?;
        tmp.persist(path)?;
        Ok(())
    }
}

const TILE: usize = 64;
const HISTORY_BYTES: usize = 64 << 20;
/// 一笔只备份第一次碰到的块。撤销时原位交换，同一份记录也可用于重做。
type MaskTiles = BTreeMap<(usize, usize), Box<[u8]>>;
enum Change {
    Mask(MaskTiles),
    Paint(paint::Before),
    Orient(Orientation),
}
impl Change {
    fn bytes(&self) -> usize {
        (match self {
            Self::Mask(m) => m.len(),
            Self::Paint(p) => 4 * p.len(),
            Self::Orient(_) => 0,
        }) * (TILE * TILE)
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Default)]
enum Tint {
    #[default]
    Rose,
    Black,
    White,
    Negative,
}
#[derive(Clone, Copy, PartialEq, Eq)]
struct Visible {
    mask: bool,
    paint: bool,
    base: bool,
    tint: Tint,
}
impl Default for Visible {
    fn default() -> Self {
        Self {
            mask: true,
            paint: true,
            base: true,
            tint: Tint::Rose,
        }
    }
}

#[derive(PartialEq, Eq, Clone, Copy)]
enum Mode {
    Overlay,
    Mask,
    Source,
}
struct Surface {
    source: Arc<RgbaImage>,
    values: Vec<u8>,
    pixels: Arc<ColorImage>,
    width: usize,
    height: usize,
    mode: Mode,
    opacity: u8,
    stroke: MaskTiles,
    paint: paint::Paint,
    visible: Visible,
    revision: u64,
    undo: Vec<Change>,
    redo: Vec<Change>,
    // 丢弃最早的撤销记录后，撤销栈为空不再等同于“未改动”。
    truncated: bool,
}
impl Surface {
    fn new(img: RgbaImage) -> Self {
        let (width, height) = (img.width() as usize, img.height() as usize);
        let mut result = Self {
            values: img.pixels().map(|p| 255 - p.0[3]).collect(),
            source: Arc::new(img),
            width,
            height,
            pixels: Arc::new(ColorImage::filled([width, height], C::BLACK)),
            mode: Mode::Overlay,
            opacity: 155,
            stroke: MaskTiles::new(),
            paint: Default::default(),
            visible: Default::default(),
            revision: 0,
            undo: vec![],
            redo: vec![],
            truncated: false,
        };
        result.refresh(0, 0, width, height);
        result
    }
    fn export(&self) -> Export {
        Export {
            source: self.source.clone(),
            mask: self.values.clone(),
            paint: self.paint.tiles.clone(),
        }
    }
    fn dirty(&self) -> bool {
        self.truncated || !self.undo.is_empty() || !self.stroke.is_empty() || self.paint.pending()
    }
    fn refresh(&mut self, left: usize, top: usize, right: usize, bottom: usize) {
        self.revision = self.revision.wrapping_add(1);
        let output = Arc::make_mut(&mut self.pixels).pixels_mut();
        let rgba = self.source.as_raw();
        let v = self.visible;
        // 分块只查找一次彩绘图块。显示用的棋盘格、色调和透明度不会进入文件。
        for ty in (top / TILE * TILE..bottom).step_by(TILE) {
            for tx in (left / TILE * TILE..right).step_by(TILE) {
                let tile = self.paint.tiles.get(&(tx, ty)).filter(|_| v.paint);
                for y in top.max(ty)..bottom.min(ty + TILE) {
                    for x in left.max(tx)..right.min(tx + TILE) {
                        let i = y * self.width + x;
                        let m = self.values[i];
                        let src = [rgba[4 * i], rgba[4 * i + 1], rgba[4 * i + 2]];
                        let rgb = match self.mode {
                            Mode::Source => src,
                            Mode::Mask => [m; 3],
                            Mode::Overlay => {
                                let mut rgb = if v.base {
                                    src
                                } else {
                                    [if (x / 12 + y / 12) % 2 == 0 { 57 } else { 78 }; 3]
                                };
                                if let Some(pixels) = tile {
                                    let [r, g, b, a] = pixels[(y - ty) * TILE + x - tx];
                                    rgb = paint::mix(rgb, [r, g, b], a);
                                }
                                if v.mask && m != 0 {
                                    let tint = match v.tint {
                                        Tint::Rose => [255, 62, 103],
                                        Tint::Black => [0; 3],
                                        Tint::White => [255; 3],
                                        Tint::Negative => rgb.map(|c| 255 - c),
                                    };
                                    let a = ((u32::from(m) * u32::from(self.opacity) + 127) / 255)
                                        as u8;
                                    rgb = paint::mix(rgb, tint, a);
                                }
                                rgb
                            }
                        };
                        output[i] = C::from_rgb(rgb[0], rgb[1], rgb[2]);
                    }
                }
            }
        }
    }
    fn capture(&mut self, x: usize, y: usize) {
        self.stroke.entry((x, y)).or_insert_with(|| {
            let mut old = vec![0; TILE * TILE];
            let n = TILE.min(self.width - x);
            for j in 0..TILE.min(self.height - y) {
                let i = (y + j) * self.width + x;
                old[j * TILE..j * TILE + n].copy_from_slice(&self.values[i..i + n]);
            }
            old.into_boxed_slice()
        });
    }
    fn finish(&mut self) {
        // 已经选满时继续画，或在空白处擦除，都不能破坏重做记录。
        self.stroke.retain(|&(x, y), tile| {
            let n = TILE.min(self.width - x);
            (0..TILE.min(self.height - y)).any(|j| {
                let i = (y + j) * self.width + x;
                self.values[i..i + n] != tile[j * TILE..j * TILE + n]
            })
        });
        if !self.stroke.is_empty() {
            let old = std::mem::take(&mut self.stroke);
            self.record(Change::Mask(old));
        }
        let before = self.paint.finish();
        if !before.is_empty() {
            self.record(Change::Paint(before));
        }
    }
    fn clear_paint(&mut self) {
        self.finish();
        let old = self.paint.clear();
        if !old.is_empty() {
            self.record(Change::Paint(old));
            self.refresh(0, 0, self.width, self.height);
        }
    }
    fn record(&mut self, change: Change) {
        self.redo.clear();
        self.undo.push(change);
        // 至少保留最后一步，避免清空大图的彩绘层后无法撤销。
        while self.undo.len() > 1
            && (self.undo.len() > 80
                || self.undo.iter().map(Change::bytes).sum::<usize>() > HISTORY_BYTES)
        {
            self.undo.remove(0);
            self.truncated = true;
        }
    }
    fn history(&mut self, redo: bool) {
        self.finish();
        let Some(mut change) = (if redo {
            self.redo.pop()
        } else {
            self.undo.pop()
        }) else {
            return;
        };
        match &mut change {
            Change::Orient(op) => self.reorient(if redo { *op } else { op.inverse() }),
            Change::Paint(tiles) => {
                for (&(x, y), old) in tiles {
                    self.paint.swap((x, y), old);
                    self.refresh(
                        x,
                        y,
                        (x + TILE).min(self.width),
                        (y + TILE).min(self.height),
                    );
                }
            }
            Change::Mask(tiles) => {
                for (&(x, y), tile) in tiles {
                    let n = TILE.min(self.width - x);
                    let rows = TILE.min(self.height - y);
                    for j in 0..rows {
                        let i = (y + j) * self.width + x;
                        tile[j * TILE..j * TILE + n].swap_with_slice(&mut self.values[i..i + n]);
                    }
                    self.refresh(x, y, x + n, y + rows);
                }
            }
        }
        if redo {
            self.undo.push(change)
        } else {
            self.redo.push(change)
        }
    }
    /// 将全图操作作为独立的一笔。未变化的块不占用撤销预算。
    fn transform(&mut self, f: impl Fn(u8) -> u8) {
        self.change(|_, v| f(v));
    }
    fn change(&mut self, f: impl Fn(usize, u8) -> u8) {
        self.finish();
        for y in (0..self.height).step_by(TILE) {
            for x in (0..self.width).step_by(TILE) {
                let right = (x + TILE).min(self.width);
                let bottom = (y + TILE).min(self.height);
                let mut changed = false;
                for j in y..bottom {
                    for i in j * self.width + x..j * self.width + right {
                        let value = f(i, self.values[i]);
                        if self.values[i] != value {
                            if !changed {
                                self.capture(x, y);
                                changed = true;
                            }
                            self.values[i] = value;
                        }
                    }
                }
                if changed {
                    self.refresh(x, y, right, bottom);
                }
            }
        }
        self.finish();
    }
    /// 填充依据遮罩值，魔棒依据原始 RGB（包含透明区域）。所有颜色都与
    /// 点击点比较，避免沿着渐变不断漂移到超出容差的颜色。
    fn fill(&mut self, at: Pos2, kind: Fill, subtract: bool) {
        let (x, y) = (at.x as usize, at.y as usize);
        if x >= self.width || y >= self.height {
            return;
        }
        let seed = y * self.width + x;
        let rgb = self.source.as_raw();
        let matches = |i: usize| {
            if kind.color {
                (0..3).all(|c| rgb[i * 4 + c].abs_diff(rgb[seed * 4 + c]) <= kind.tolerance)
            } else {
                self.values[i].abs_diff(self.values[seed]) <= kind.tolerance
            }
        };
        // 显式队列，避免大面积纯色导致递归栈溢出。标记入队而非出队，
        // 相邻扫描线共用的像素只访问一次。
        let mut region = vec![0u8; self.values.len()];
        if kind.contiguous {
            let mut pending = std::collections::VecDeque::from([seed]);
            region[seed] = 1;
            while let Some(i) = pending.pop_front() {
                let mut visit = |j: usize| {
                    if region[j] == 0 {
                        if matches(j) {
                            region[j] = 1;
                            pending.push_back(j);
                        } else {
                            region[j] = 2;
                        }
                    }
                };
                let x = i % self.width;
                if x > 0 {
                    visit(i - 1);
                }
                if x + 1 < self.width {
                    visit(i + 1);
                }
                if i >= self.width {
                    visit(i - self.width);
                }
                if i + self.width < self.values.len() {
                    visit(i + self.width);
                }
            }
        } else {
            for (i, v) in region.iter_mut().enumerate() {
                *v = u8::from(matches(i));
            }
        }
        let target = if subtract { 0 } else { 255 };
        self.change(|i, v| if region[i] == 1 { target } else { v });
    }
    /// 对线段胶囊求距离，避免鼠标移动过快时产生断点。半透明
    /// 笔触以本笔起始值为基准，交叠处不会随刷新率不断变深。
    fn line(&mut self, a: Pos2, b: Pos2, brush: Brush) {
        self.pressure_line(a, b, brush, 1., 1.);
    }

    /// 压力同时影响半径和强度。在两个采样点间沿笔画插值，快速移动时
    /// 仍有连续覆盖。抬笔的零压力不应被当成一次全强度的鼠标点击。
    fn pressure_line(&mut self, a: Pos2, b: Pos2, brush: Brush, from: f32, to: f32) {
        let Brush {
            radius,
            hardness,
            strength,
            erase,
            ink,
        } = brush;
        let bound = radius * from.max(to) + 1.;
        let min = a.min(b) - egui::Vec2::splat(bound);
        let max = a.max(b) + egui::Vec2::splat(bound);
        let (left, top) = (min.x as usize, min.y as usize);
        let (right, bottom) = (
            (max.x as usize).min(self.width),
            (max.y as usize).min(self.height),
        );
        if left >= right || top >= bottom {
            return;
        }
        let ab = b - a;
        let len = ab.length_sq().max(0.00001);
        let weight = |x: usize, y: usize| {
            let d = pos2(x as f32 + 0.5, y as f32 + 0.5) - a;
            let t = (d.dot(ab) / len).clamp(0., 1.);
            let coverage = |delta: egui::Vec2, p: f32| {
                let r = radius * p;
                let falloff = (r * (1. - hardness)).max(1.);
                ((r + 0.5 - delta.length()) / falloff).clamp(0., 1.) * strength * p
            };
            let k = coverage(d - ab * t, from + (to - from) * t);
            // 原地加压和短距离快速加压时，较大的端点圆可能越过投影点。
            // 等压直接走普通胶囊，保留鼠标路径原有的覆盖率和开销。
            if from < to {
                k.max(coverage(d - ab, to))
            } else if from > to {
                k.max(coverage(d, from))
            } else {
                k
            }
        };
        for ty in ((top / TILE) * TILE..bottom).step_by(TILE) {
            for tx in ((left / TILE) * TILE..right).step_by(TILE) {
                let mut captured = false;
                let mut changed = false;
                let xmax = right.min(tx + TILE);
                let ymax = bottom.min(ty + TILE);
                if let Some(rgb) = ink {
                    let bounds = [left.max(tx), top.max(ty), xmax, ymax];
                    if self.paint.segment(bounds, rgb, erase, weight) {
                        self.refresh(bounds[0], bounds[1], xmax, ymax);
                    }
                    continue;
                }
                for y in top.max(ty)..ymax {
                    for x in left.max(tx)..xmax {
                        let k = weight(x, y);
                        if k <= 0. {
                            continue;
                        }
                        let i = y * self.width + x;
                        if !captured {
                            self.capture(tx, ty);
                            captured = true;
                        }
                        let old = self.stroke[&(tx, ty)][(y - ty) * TILE + x - tx] as f32;
                        let value = if erase {
                            self.values[i].min((old * (1. - k)).round() as u8)
                        } else {
                            self.values[i].max((old + (255. - old) * k).round() as u8)
                        };
                        changed |= self.values[i] != value;
                        self.values[i] = value;
                    }
                }
                if changed {
                    self.refresh(left.max(tx), top.max(ty), xmax, ymax);
                }
            }
        }
    }
}

#[derive(Clone, Copy)]
struct Fill {
    color: bool,
    tolerance: u8,
    contiguous: bool,
}

#[derive(Clone, Copy)]
struct Brush {
    /// None 只编辑遮罩，Some 在透明彩绘层上工作，橡皮也沿用落笔时的图层。
    ink: Option<[u8; 3]>,
    radius: f32,
    hardness: f32,
    strength: f32,
    erase: bool,
}
impl Default for Brush {
    fn default() -> Self {
        Self {
            radius: 36.,
            hardness: 0.85,
            strength: 1.,
            erase: false,
            ink: None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn surface() -> Surface {
        Surface::new(RgbaImage::from_pixel(
            275,
            121,
            image::Rgba([3, 47, 230, 255]),
        ))
    }
    #[test]
    fn soft_stroke_is_continuous_and_independent_of_sampling_rate() {
        let mut a = surface();
        let mut b = surface();
        let brush = Brush {
            strength: 0.65,
            radius: 12.,
            hardness: 0.5,
            erase: false,
            ink: None,
        };
        a.line(pos2(-10., 60.), pos2(276., 60.), brush);
        for x in -10..276 {
            b.line(pos2(x as f32, 60.), pos2(x as f32 + 1., 60.), brush);
        }
        assert_eq!(a.values, b.values);
        assert!(a.values[60 * 275..61 * 275].iter().all(|&v| v == 166));
        assert!((1..166).contains(&a.values[69 * 275]));
        a.finish();
        assert_eq!(a.undo[0].bytes(), 10 * TILE * TILE);
        let drawn = a.values.clone();
        a.history(false);
        assert!(!a.dirty() && a.values.iter().all(|v| *v == 0));
        a.history(true);
        assert_eq!(a.values, drawn);
        a.transform(|v| 255 - v);
        a.history(false);
        assert_eq!(a.values, drawn);
        a.transform(|_| 0);
        assert!(a.redo.is_empty());
    }
    #[test]
    fn alpha_roundtrip_preserves_hidden_rgb_and_nonmultiple_edges() {
        let mut a = surface();
        let p = pos2(274.5, 120.5);
        a.line(p, p, Brush::default());
        a.finish();
        let exported = a.export().png().unwrap();
        let image = decode(&exported).unwrap();
        assert_eq!(image.get_pixel(274, 120).0, [3, 47, 230, 0]);
        let mut restored = Surface::new(image);
        assert_eq!(restored.values, a.values);
        restored.line(
            p,
            p,
            Brush {
                erase: true,
                ..Default::default()
            },
        );
        restored.finish();
        assert_eq!(
            decode(&restored.export().png().unwrap())
                .unwrap()
                .get_pixel(274, 120)
                .0,
            [3, 47, 230, 255]
        );
        restored.history(false);
        assert_eq!(restored.values, a.values);
    }
    #[test]
    fn fill_respects_barriers_and_uses_rgb_under_alpha() {
        let img = RgbaImage::from_fn(5, 4, |x, _| {
            image::Rgba([
                if x == 2 { 90 } else { 20 + x as u8 },
                10,
                20,
                if x == 2 { 0 } else { 255 },
            ])
        });
        let mut a = Surface::new(img);
        let mut kind = Fill {
            color: false,
            tolerance: 0,
            contiguous: true,
        };
        a.fill(pos2(0., 0.), kind, false);
        assert_eq!(a.values[..5], [255, 255, 255, 0, 0]);
        a.history(false);
        a.line(
            pos2(0., 0.),
            pos2(1., 0.),
            Brush {
                radius: 0.5,
                erase: true,
                ..Default::default()
            },
        );
        a.finish();
        assert_eq!(a.redo.len(), 1);
        kind.color = true;
        kind.tolerance = 4;
        kind.contiguous = false;
        a.fill(pos2(0., 0.), kind, false);
        assert!(a.values.iter().all(|v| *v == 255));
        a.fill(pos2(2., 0.), kind, true);
        assert_eq!(a.values[..5], [255, 255, 0, 255, 255]);
    }
    #[test]
    fn annotated_paths_use_the_backend_view_endpoint() {
        assert_eq!(
            descriptor("输入/子目录/例子.png [temp]").unwrap(),
            json!({"subfolder":"输入/子目录","filename":"例子.png","type":"temp"})
        );
        assert_eq!(descriptor("test.png").unwrap()["type"], "input");
        for name in ["", "../x", "/other/image.png", "D:/input.png"] {
            assert!(descriptor(name).is_err());
        }
        assert_eq!(
            filename(&json!({"widgets_values":{"image":"a.png"}})),
            "a.png"
        );
    }
}

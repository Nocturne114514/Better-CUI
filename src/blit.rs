//! 遮罩编辑和媒体查看器共用的 CPU 位图缩放。常规 UI 继续使用 egui 的三角形渲染器。
//! 对轴对齐的全屏图片，预先计算采样坐标，分行双线性插值，代价只取决于可见像素。
#[cfg(target_arch = "x86_64")]
mod avx2;
#[cfg(test)]
mod checks;
#[cfg(test)]
mod reference;
use egui::{Color32, ColorImage, Rect};
use std::sync::{Arc, Weak};

pub struct Blit {
    pub image: Arc<ColorImage>,
    pub target: Rect,
    pub clip: Rect,
    /// 音频播放线用相对于完整波形的坐标表示，缩放和平移时与内容一起裁切。
    pub playhead: Option<f32>,
}

#[derive(Clone, Copy)]
struct Tap {
    lo: usize,
    hi: usize,
    weight: u32,
}
fn sample(pixel: usize, origin: f32, scale: f32, count: usize) -> Tap {
    // 目标像素与源像素都在中心采样。边界延拓，避免放大后图像边缘出现黑线。
    let center = ((pixel as f32 + 0.5 - origin) * scale - 0.5).clamp(0., (count - 1) as f32);
    let lo = center as usize;
    Tap {
        lo,
        hi: (lo + 1).min(count - 1),
        weight: ((center - lo as f32) * 256.).round() as u32,
    }
}
// 每个通道保留 8 位小数。水平插值最大为 255*256，放入 u16 无损。
// 即使平移跨过多个源行，只保留当前一对行，额外内存与可见宽度成正比。
type Wide = [u16; 4];
#[derive(Default)]
struct Scanline {
    index: Option<usize>,
    data: Vec<Wide>,
}

struct Columns {
    taps: Vec<Tap>,
    #[cfg(target_arch = "x86_64")]
    quads: Vec<avx2::Quad>,
}

impl Columns {
    fn new(taps: Vec<Tap>, width: usize, vector: bool) -> Self {
        #[cfg(target_arch = "x86_64")]
        let quads = if width >= 2 && vector && std::arch::is_x86_feature_detected!("avx2") {
            taps.as_chunks::<4>()
                .0
                .iter()
                .map(avx2::Quad::new)
                .collect()
        } else {
            vec![]
        };
        #[cfg(not(target_arch = "x86_64"))]
        let _ = (width, vector);
        Self {
            taps,
            #[cfg(target_arch = "x86_64")]
            quads,
        }
    }
}

impl Scanline {
    fn load(&mut self, index: usize, src: &[Color32], stride: usize, cols: &Columns) {
        if self.index == Some(index) {
            return;
        }
        let line = &src[index * stride..][..stride];
        self.data.resize(cols.taps.len(), [0; 4]);
        #[cfg(target_arch = "x86_64")]
        let start = if !cols.quads.is_empty() {
            // SAFETY: Columns 只会在运行时检测到 AVX2 且宽度足够时构建采样组。
            unsafe {
                avx2::horizontal(self.data.as_chunks_mut::<4>().0, line, &cols.quads);
            }
            cols.quads.len() * 4
        } else {
            0
        };
        #[cfg(not(target_arch = "x86_64"))]
        let start = 0;
        for (out, t) in self.data[start..].iter_mut().zip(&cols.taps[start..]) {
            let a = line[t.lo].to_array();
            let b = line[t.hi].to_array();
            let fx = t.weight as u16;
            *out = std::array::from_fn(|c| u16::from(a[c]) * (256 - fx) + u16::from(b[c]) * fx);
        }
        self.index = Some(index);
    }
}

fn blend(dst: &mut [u8; 4], mut pixel: [u8; 4]) {
    let inv = u16::from(255 - pixel[3]);
    if inv != 0 {
        for i in 0..3 {
            let bg = (u16::from(dst[i]) * inv + 127) / 255;
            pixel[i] = pixel[i].saturating_add(bg as u8);
        }
        pixel[3] = 255;
    }
    *dst = pixel;
}

fn vertical(dst: &mut [[u8; 4]], top: &[Wide], bottom: &[Wide], fy: u32, vector: bool) {
    debug_assert_eq!(dst.len(), top.len());
    debug_assert_eq!(dst.len(), bottom.len());
    #[cfg(not(target_arch = "x86_64"))]
    let (start, _) = (0, vector);
    #[cfg(target_arch = "x86_64")]
    let start = if vector && std::arch::is_x86_feature_detected!("avx2") {
        let (out, _) = dst.as_chunks_mut::<8>();
        let (a, _) = top.as_chunks::<8>();
        let (b, _) = bottom.as_chunks::<8>();
        // SAFETY: 已在当前处理器确认 AVX2，最后不足八个像素的部分始终单独处理。
        unsafe { avx2::rows(out, a, b, fy) }
        out.len() * 8
    } else {
        0
    };
    for ((out, a), b) in dst[start..]
        .iter_mut()
        .zip(&top[start..])
        .zip(&bottom[start..])
    {
        let pixel = std::array::from_fn(|i| {
            ((u32::from(a[i]) * (256 - fy) + u32::from(b[i]) * fy + 32768) >> 16) as u8
        });
        blend(out, pixel);
    }
}

/// 窗口缓存只保留弱引用，关闭查看器后不会延长大图的生命周期。
/// Arc::make_mut 对存在弱引用的遮罩要么分离原分配，要么复制；旧标记绝不会
/// 误认更新后的像素。弱引用也避免释放后地址重用导致的误命中。
pub(crate) struct Stamp {
    image: Weak<ColorImage>,
    target: Rect,
    clip: Rect,
    playhead: Option<f32>,
}
impl Stamp {
    pub(crate) fn matches(&self, blit: &Blit) -> bool {
        self.image.as_ptr() == Arc::as_ptr(&blit.image)
            && self.target == blit.target
            && self.clip == blit.clip
            && self.playhead == blit.playhead
    }
}

impl Blit {
    pub(crate) fn stamp(&self) -> Stamp {
        Stamp {
            image: Arc::downgrade(&self.image),
            target: self.target,
            clip: self.clip,
            playhead: self.playhead,
        }
    }
    pub fn composite(&self, dest: &mut [[u8; 4]], width: usize, ppp: f32) {
        self.draw(dest, width, ppp, true);
    }

    fn draw(&self, dest: &mut [[u8; 4]], width: usize, ppp: f32, vector: bool) {
        if let Some(paint) = self.prepare(width, dest.len() / width.max(1), ppp, vector) {
            paint(0, dest);
        }
    }

    /// 一帧只计算一份列采样表，行缓存则由执行该条带的线程独占。
    /// first 为条带起始物理行号。继续使用全窗坐标取样，跨带处不改变舍入。
    pub(crate) fn prepare(
        &self,
        width: usize,
        height: usize,
        ppp: f32,
        vector: bool,
    ) -> Option<impl Fn(usize, &mut [[u8; 4]]) + Sync + '_> {
        let area = self.target.intersect(self.clip);
        if !area.is_positive() || width == 0 || ppp <= 0. {
            return None;
        }
        let start_x = ((area.left() * ppp).round() as usize).min(width);
        let end_x = ((area.right() * ppp).round() as usize).min(width);
        let start_y = ((area.top() * ppp).round() as usize).min(height);
        let end_y = ((area.bottom() * ppp).round() as usize).min(height);
        if start_x >= end_x || start_y >= end_y {
            return None;
        }
        let [w, h] = self.image.resolution();
        if w == 0 || h == 0 {
            return None;
        }
        let pixels = self.image.pixels();
        let src_scale_x = w as f32 / (self.target.width() * ppp);
        let src_scale_y = h as f32 / (self.target.height() * ppp);
        let taps: Vec<_> = (start_x..end_x)
            .map(|x| sample(x, self.target.left() * ppp, src_scale_x, w))
            .collect();
        let cursor = self
            .playhead
            .map(|t| ((self.target.left() + self.target.width() * t) * ppp).floor() as isize);
        // 100% 显示且中心对齐时无需滤波。必须核对量化后的实际采样位置，
        // 不能只凭宽度判断，否则半像素平移或 DPI 换算会错位。
        let left = taps[0].lo;
        let direct = taps
            .iter()
            .enumerate()
            .all(|(i, t)| t.weight == 0 && t.lo == left + i);
        let columns = Columns::new(taps, w, vector);
        Some(move |first: usize, dest: &mut [[u8; 4]]| {
            let mut upper = Scanline::default();
            let mut lower = Scanline::default();
            for (local, row) in dest
                .chunks_exact_mut(width)
                .enumerate()
                .take(end_y.saturating_sub(first))
                .skip(start_y.saturating_sub(first))
            {
                let y = first + local;
                let ty = sample(y, self.target.top() * ppp, src_scale_y, h);
                let out = &mut row[start_x..end_x];
                if direct && ty.weight == 0 {
                    let i = ty.lo * w + left;
                    for (d, p) in out.iter_mut().zip(&pixels[i..i + end_x - start_x]) {
                        blend(d, p.to_array());
                    }
                } else {
                    // 缩放时目标行通常会重复使用已有的两行，或把上一行的下邻行改作上邻行。
                    if lower.index == Some(ty.lo) {
                        std::mem::swap(&mut lower, &mut upper);
                    }
                    upper.load(ty.lo, pixels, w, &columns);
                    let bottom = if ty.hi == ty.lo || ty.weight == 0 {
                        &upper.data
                    } else {
                        lower.load(ty.hi, pixels, w, &columns);
                        &lower.data
                    };
                    vertical(out, &upper.data, bottom, ty.weight, vector);
                }
                // 后合成的波形会遮住 egui 图元，播放位置必须在此处最后绘制。
                if let Some(x) = cursor {
                    let lo = x.max(start_x as isize);
                    let hi = (x + (1.5 * ppp).ceil() as isize).min(end_x as isize);
                    if lo < hi {
                        row[lo as usize..hi as usize].fill([255, 192, 94, 255]);
                    }
                }
            }
        })
    }
}

/// 在窗口提供的像素里原地转换，不保留第二个全尺寸帧缓冲。必须在此区域的
/// 透明混合全部完成后调用。离屏截图仍按原来的 RGBA 顺序保存。
pub fn window(rgba: &mut [[u8; 4]]) {
    #[cfg(target_arch = "x86_64")]
    let start = if std::arch::is_x86_feature_detected!("avx2") {
        let (pixels, _) = rgba.as_chunks_mut::<8>();
        // SAFETY: 已检测硬件并限定每块恰好 8 个像素。
        unsafe {
            avx2::window(pixels);
        }
        pixels.len() * 8
    } else {
        0
    };
    #[cfg(not(target_arch = "x86_64"))]
    let start = 0;
    for pixel in &mut rgba[start..] {
        let [r, g, b, _] = *pixel;
        *pixel = u32::from_be_bytes([0, r, g, b]).to_ne_bytes();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use egui::{pos2, vec2};
    #[test]
    fn clip_pan_and_dpi() {
        let image = Arc::new(ColorImage::from_rgba_unmultiplied(
            [2, 1],
            &[255, 0, 0, 255, 0, 0, 255, 255],
        ));
        let target = Rect::from_min_size(pos2(-0.5, 0.), vec2(2., 1.));
        let clip = Rect::from_min_size(pos2(0., 0.), vec2(1., 1.));
        let mut pixels = [[0; 4]; 8];
        Blit {
            image,
            playhead: None,
            target,
            clip,
        }
        .composite(&mut pixels, 4, 2.);
        assert_eq!(pixels[0], [191, 0, 64, 255]);
        assert_eq!(pixels[1], [64, 0, 191, 255]);
        assert_eq!(pixels[4], pixels[0]);
        assert_eq!(pixels[2], [0; 4]);
    }
    #[test]
    fn alpha_is_applied_once() {
        let image = Arc::new(ColorImage::from_rgba_unmultiplied(
            [1, 1],
            &[255, 0, 0, 128],
        ));
        let target = Rect::from_min_size(pos2(0., 0.), vec2(1., 1.));
        let mut pixels = [[0, 0, 255, 255]];
        Blit {
            image,
            playhead: None,
            target,
            clip: target,
        }
        .composite(&mut pixels, 1, 1.);
        assert_eq!(pixels[0], [128, 0, 127, 255]);
    }
}

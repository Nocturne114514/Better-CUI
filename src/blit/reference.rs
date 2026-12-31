//! 旧的逐像素算法仅供测试。采样、取整、混合独立于生产实现，避免同时引入同一误差。
use super::Blit;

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
impl Blit {
    pub(super) fn reference(&self, dest: &mut [[u8; 4]], width: usize, ppp: f32) {
        let area = self.target.intersect(self.clip);
        if !area.is_positive() {
            return;
        }
        let height = dest.len() / width;
        let start_x = ((area.left() * ppp).round() as usize).min(width);
        let end_x = ((area.right() * ppp).round() as usize).min(width);
        let start_y = ((area.top() * ppp).round() as usize).min(height);
        let end_y = ((area.bottom() * ppp).round() as usize).min(height);
        if start_x >= end_x || start_y >= end_y {
            return;
        }
        let [w, h] = self.image.resolution();
        let pixels = self.image.pixels();
        let src_scale_x = w as f32 / (self.target.width() * ppp);
        let src_scale_y = h as f32 / (self.target.height() * ppp);
        let taps: Vec<_> = (start_x..end_x)
            .map(|x| sample(x, self.target.left() * ppp, src_scale_x, w))
            .collect();
        let cursor = self
            .playhead
            .map(|t| ((self.target.left() + self.target.width() * t) * ppp).floor() as isize);
        for (y, row) in dest
            .chunks_exact_mut(width)
            .enumerate()
            .take(end_y)
            .skip(start_y)
        {
            let ty = sample(y, self.target.top() * ppp, src_scale_y, h);
            let upper = &pixels[ty.lo * w..][..w];
            let lower = &pixels[ty.hi * w..][..w];
            let fy = ty.weight;
            for (dst, tx) in row[start_x..end_x].iter_mut().zip(&taps) {
                let fx = tx.weight;
                let a = upper[tx.lo].to_array();
                let b = upper[tx.hi].to_array();
                let c = lower[tx.lo].to_array();
                let d = lower[tx.hi].to_array();
                let channel = |i: usize| {
                    let top = u32::from(a[i]) * (256 - fx) + u32::from(b[i]) * fx;
                    let bottom = u32::from(c[i]) * (256 - fx) + u32::from(d[i]) * fx;
                    ((top * (256 - fy) + bottom * fy + 32768) >> 16) as u8
                };
                // egui 的颜色已经预乘 alpha，目标窗口背景为不透明色。
                let alpha = channel(3);
                let mut out = [channel(0), channel(1), channel(2), 255];
                if alpha != 255 {
                    for i in 0..3 {
                        let bg = (u16::from(dst[i]) * u16::from(255 - alpha) + 127) / 255;
                        out[i] = out[i].saturating_add(bg as u8);
                    }
                }
                *dst = out;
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
    }
}

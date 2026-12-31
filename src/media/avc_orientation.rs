//! MP4 tkhd 的显示矩阵只作用在可见图像，不能改变 H.264 参考帧或时间表。
//! 在 YUV 转换和预览缩小后执行无插值的像素重排，4K 片源只需转置 1080p 预览。
use super::*;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) struct Orientation {
    transpose: bool,
    flip_x: bool,
    flip_y: bool,
}

impl Orientation {
    /// tkhd 使用行向量，显示坐标为 (a*x + c*y, b*x + d*y)，线性系数是 16.16。
    /// 平移由取整幅画面的包围盒抵消。透视项由调用者单独校验。
    pub(super) fn read([a, b, c, d]: [i32; 4]) -> Result<Self> {
        let unit = |v: i32| v.unsigned_abs() == 1 << 16;
        let transpose = a == 0 && d == 0 && unit(b) && unit(c);
        ensure!(
            transpose || (b == 0 && c == 0 && unit(a) && unit(d)),
            "视频轨道包含非正交旋转、缩放或错切，需要兼容路径"
        );
        Ok(Self {
            transpose,
            flip_x: a < 0 || c < 0,
            flip_y: b < 0 || d < 0,
        })
    }

    /// 交换宽高是自身的逆运算，可同时用于文件尺寸转显示尺寸和反向推算缩小尺寸。
    pub(super) fn dimensions(self, [w, h]: [usize; 2]) -> [usize; 2] {
        if self.transpose { [h, w] } else { [w, h] }
    }

    pub(super) fn preview(self, frame: &DecodedYUV<'_>, size: [usize; 2]) -> ColorImage {
        self.arrange(convert(frame, self.dimensions(size)))
    }

    pub(super) fn arrange(self, mut image: ColorImage) -> ColorImage {
        let [w, h] = image.resolution();
        if !self.transpose {
            // 无旋转是最常见路径，直接移交已有像素。180° 和单轴镜像可以原地完成。
            match (self.flip_x, self.flip_y) {
                (false, false) => (),
                (true, true) => image.pixels_mut().reverse(),
                (true, false) => image
                    .pixels_mut()
                    .chunks_exact_mut(w)
                    .for_each(|row| row.reverse()),
                (false, true) => {
                    let (first, second) = image.pixels_mut().split_at_mut(w * (h / 2));
                    for (top, bottom) in first.chunks_exact_mut(w).zip(second.rchunks_exact_mut(w))
                    {
                        top.swap_with_slice(bottom);
                    }
                }
            }
            return image;
        }

        // 一次只转置一条窄带，使跨行访问的源像素可复用缓存行。按显示行连续写入，
        // 避免按旋转方向在两张大图之间进行大步幅散写。非整块边缘只访问真实像素。
        let src = image.pixels();
        let mut out = vec![C::TRANSPARENT; w * h];
        const STRIP: usize = 32;
        for base in (0..h).step_by(STRIP) {
            let rows = (h - base).min(STRIP);
            let start = if self.flip_x { h - base - rows } else { base };
            for (x, dest) in out.chunks_exact_mut(h).enumerate() {
                let col = if self.flip_y { w - 1 - x } else { x };
                let pixels = &mut dest[start..start + rows];
                let band = &src[base * w..(base + rows) * w];
                if self.flip_x {
                    for (p, line) in pixels.iter_mut().zip(band.rchunks_exact(w)) {
                        *p = line[col];
                    }
                } else {
                    for (p, line) in pixels.iter_mut().zip(band.chunks_exact(w)) {
                        *p = line[col];
                    }
                }
            }
        }
        ColorImage::new([h, w], out)
    }
}

//! 遮罩编辑器的整图变换。坐标按像素索引置换，不插值，也不对透明 RGB
//! 做预乘。历史仅记录方向，在恢复早期图块前先恢复它们所属的坐标系。
use super::*;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Orientation {
    Clockwise,
    Counterclockwise,
    Horizontal,
    Vertical,
}

impl Orientation {
    pub(super) fn inverse(self) -> Self {
        match self {
            Self::Clockwise => Self::Counterclockwise,
            Self::Counterclockwise => Self::Clockwise,
            flip => flip,
        }
    }

    /// 源和目标使用左上角原点。旋转后旧的高度成为新宽度。
    fn map(self, x: usize, y: usize, w: usize, h: usize) -> (usize, usize) {
        match self {
            Self::Clockwise => (h - 1 - y, x),
            Self::Counterclockwise => (y, w - 1 - x),
            Self::Horizontal => (w - 1 - x, y),
            Self::Vertical => (x, h - 1 - y),
        }
    }

    /// 彩绘按非空块存储。尺寸不整除 TILE 时，一个块可能横跨多个新块。
    /// 逐块搬运，避免为了少量笔迹临时展开两张全尺寸透明图片。
    fn paint(self, tiles: &mut paint::Tiles, w: usize, h: usize) {
        for ((left, top), src) in std::mem::take(tiles) {
            for j in 0..TILE.min(h - top) {
                let width = TILE.min(w - left);
                let mut start = 0;
                while start < width {
                    let (x, y) = self.map(left + start, top + j, w, h);
                    // 源行在目标中沿某一轴正向或反向移动。只在穿越图块边界时
                    // 查表、取得独占引用；整行最多分两段，透明段不分配目标块。
                    let room = match self {
                        Self::Clockwise => TILE - y % TILE,
                        Self::Counterclockwise => y % TILE + 1,
                        Self::Horizontal => x % TILE + 1,
                        Self::Vertical => TILE - x % TILE,
                    };
                    let end = width.min(start + room);
                    let run = &src[j * TILE + start..j * TILE + end];
                    if run.iter().any(|p| p[3] != 0) {
                        let key = (x / TILE * TILE, y / TILE * TILE);
                        let tile = tiles
                            .entry(key)
                            .or_insert_with(|| Arc::new(vec![[0; 4]; TILE * TILE]));
                        let dst = Arc::get_mut(tile).expect("目标图块由本次操作独占");
                        for (i, &color) in run.iter().enumerate() {
                            let (dx, dy) = self.map(left + start + i, top + j, w, h);
                            dst[(dy - key.1) * TILE + dx - key.0] = color;
                        }
                    }
                    start = end;
                }
            }
        }
    }
}

impl Surface {
    pub(super) fn orient(&mut self, op: Orientation) {
        self.finish();
        self.reorient(op);
        self.record(Change::Orient(op));
    }

    /// 同步变换三个可导出图层，最后按当前可见性重新合成。只更换自己的
    /// source，已经交给导出线程的 Arc 继续指向操作之前的完整快照。
    pub(super) fn reorient(&mut self, op: Orientation) {
        let (w, h) = (self.width, self.height);
        let swap = matches!(op, Orientation::Clockwise | Orientation::Counterclockwise);
        let (nw, nh) = if swap { (h, w) } else { (w, h) };
        let mut source = RgbaImage::new(nw as u32, nh as u32);
        let mut mask = vec![0; w * h];
        // 分块转置，让读和写都局限在较小的缓存范围内。
        for top in (0..h).step_by(TILE) {
            for left in (0..w).step_by(TILE) {
                for y in top..h.min(top + TILE) {
                    for x in left..w.min(left + TILE) {
                        let (dx, dy) = op.map(x, y, w, h);
                        source.put_pixel(
                            dx as u32,
                            dy as u32,
                            *self.source.get_pixel(x as u32, y as u32),
                        );
                        mask[dy * nw + dx] = self.values[y * w + x];
                    }
                }
            }
        }
        self.source = Arc::new(source);
        self.values = mask;
        op.paint(&mut self.paint.tiles, w, h);
        self.width = nw;
        self.height = nh;
        if w != nw {
            self.pixels = Arc::new(ColorImage::filled([nw, nh], C::BLACK));
        }
        self.refresh(0, 0, nw, nh);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::imageops;
    use layers::Output;

    fn layers(s: &Surface) -> Vec<RgbaImage> {
        let e = s.export();
        [
            Output::BaseMask,
            Output::Paint,
            Output::Painted,
            Output::Composite,
        ]
        .into_iter()
        .map(|kind| {
            image::load_from_memory(&e.encode(kind).unwrap())
                .unwrap()
                .into_rgba8()
        })
        .collect()
    }

    /// 非整块尺寸、透明 RGB 和跨块半透明彩笔。独立用 imageops 处理已导出图，
    /// 可以发现只转了显示层、只转了遮罩或把某个边缘补白的错误。
    #[test]
    fn all_orientations_preserve_tiles_and_history() {
        let source = RgbaImage::from_fn(131, 77, |x, y| {
            image::Rgba([x as u8, y as u8, 139, (x * y % 256) as u8])
        });
        for op in [
            Orientation::Clockwise,
            Orientation::Counterclockwise,
            Orientation::Horizontal,
            Orientation::Vertical,
        ] {
            let mut s = Surface::new(source.clone());
            let before = layers(&s);
            let b = Brush {
                ink: Some([24, 159, 230]),
                strength: 0.65,
                radius: 10.,
                ..Default::default()
            };
            s.line(pos2(1., 76.), pos2(130., 1.), b);
            s.finish();
            let painted = layers(&s);
            let retained = s.export();
            s.orient(op);
            assert_eq!(s.undo.last().unwrap().bytes(), 0);
            let expected: Vec<_> = painted
                .iter()
                .map(|img| match op {
                    Orientation::Clockwise => imageops::rotate90(img),
                    Orientation::Counterclockwise => imageops::rotate270(img),
                    Orientation::Horizontal => imageops::flip_horizontal(img),
                    Orientation::Vertical => imageops::flip_vertical(img),
                })
                .collect();
            assert!(layers(&s) == expected, "{op:?}");
            assert_eq!(s.pixels.resolution(), [s.width, s.height]);
            assert_eq!(
                image::load_from_memory(&retained.png().unwrap())
                    .unwrap()
                    .to_rgba8(),
                painted[3]
            );
            // 旋转之后还有新的遮罩历史，旧的彩绘记录仍以原图坐标保存。
            let p = pos2(26., 24.);
            s.line(p, p, Brush::default());
            s.finish();
            let edited = layers(&s);
            s.history(false);
            assert!(layers(&s) == expected);
            s.history(false);
            assert!(layers(&s) == painted);
            s.history(false);
            assert!(layers(&s) == before);
            assert!(!s.dirty());
            for _ in 0..3 {
                s.history(true);
            }
            assert!(layers(&s) == edited);
        }
    }
}

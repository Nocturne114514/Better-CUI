//! 彩绘层独立存储直通 alpha。只为有颜色的块分配内存，导出线程和历史记录
//! 通过 Arc 共享不变的块。擦除后可还原底图，包括遮罩下肉眼看不到的 RGB。
use super::*;

type Coord = (usize, usize);
type Pixels = Arc<Vec<[u8; 4]>>;
pub(super) type Tiles = BTreeMap<Coord, Pixels>;
pub(super) type Before = BTreeMap<Coord, Option<Pixels>>;

#[derive(Default)]
pub(super) struct Paint {
    pub tiles: Tiles,
    before: Before,
    // 本笔在每个像素的最大覆盖率。透明度不能充当覆盖率，旧像素可能已经完全不透明。
    coverage: BTreeMap<Coord, Box<[u8]>>,
}

pub(super) fn mix(base: [u8; 3], rgb: [u8; 3], alpha: u8) -> [u8; 3] {
    let a = u32::from(alpha);
    std::array::from_fn(|c| {
        ((u32::from(rgb[c]) * a + u32::from(base[c]) * (255 - a) + 127) / 255) as u8
    })
}

/// 源在目标之上。中间值保留两个 8 位因子的乘积，避免低透明度反复取整形成暗边。
fn dab(old: [u8; 4], ink: [u8; 3], k: u8, erase: bool) -> [u8; 4] {
    let left = u32::from(old[3]) * (255 - u32::from(k));
    if erase {
        let a = ((left + 127) / 255) as u8;
        return if a == 0 {
            [0; 4]
        } else {
            [old[0], old[1], old[2], a]
        };
    }
    let added = u32::from(k) * 255;
    let total = left + added;
    if total == 0 {
        return [0; 4];
    }
    let mut pixel = [0; 4];
    for c in 0..3 {
        pixel[c] =
            ((u32::from(ink[c]) * added + u32::from(old[c]) * left + total / 2) / total) as u8;
    }
    pixel[3] = ((total + 127) / 255) as u8;
    pixel
}

impl Paint {
    pub fn pending(&self) -> bool {
        !self.before.is_empty()
    }

    /// 从后端独立笔迹图恢复非空块。不要把底图颜色烘焙进来，否则橡皮无法擦回底色。
    pub fn from_image(img: &RgbaImage) -> Self {
        let mut paint = Self::default();
        for (x, y, p) in img.enumerate_pixels() {
            if p[3] == 0 {
                continue;
            }
            let (x, y) = (x as usize, y as usize);
            let pos = (x / TILE * TILE, y / TILE * TILE);
            let tile = paint
                .tiles
                .entry(pos)
                .or_insert_with(|| Arc::new(vec![[0; 4]; TILE * TILE]));
            Arc::get_mut(tile).unwrap()[y % TILE * TILE + x % TILE] = p.0;
        }
        paint
    }

    /// 范围限定在同一块内。只有画笔实际碰到像素才保存快照，长对角线不会占满外接矩形。
    pub fn segment(
        &mut self,
        bounds: [usize; 4],
        ink: [u8; 3],
        erase: bool,
        weight: impl Fn(usize, usize) -> f32,
    ) -> bool {
        let [x0, y0, x1, y1] = bounds;
        let key = (x0 / TILE * TILE, y0 / TILE * TILE);
        if erase && !self.tiles.contains_key(&key) {
            return false;
        }
        let mut touched = false;
        let mut hits = (y0..y1)
            .flat_map(|y| (x0..x1).map(move |x| (x, y)))
            .filter_map(|(x, y)| {
                let k = (255. * weight(x, y)).round() as u8;
                (k > 0).then_some(((y - key.1) * TILE + x - key.0, k))
            })
            .peekable();
        if hits.peek().is_none() {
            return false;
        }
        let original = self
            .before
            .entry(key)
            .or_insert_with(|| self.tiles.get(&key).cloned());
        let coverage = self
            .coverage
            .entry(key)
            .or_insert_with(|| vec![0; TILE * TILE].into_boxed_slice());
        let dst = self
            .tiles
            .entry(key)
            .or_insert_with(|| Arc::new(vec![[0; 4]; TILE * TILE]));
        let output = Arc::make_mut(dst);
        for (i, k) in hits {
            if k <= coverage[i] {
                continue;
            }
            coverage[i] = k;
            let old = original.as_ref().map_or([0; 4], |p| p[i]);
            let value = dab(old, ink, k, erase);
            touched |= output[i] != value;
            output[i] = value;
        }
        touched
    }

    pub fn finish(&mut self) -> Before {
        self.coverage.clear();
        let mut before = std::mem::take(&mut self.before);
        before.retain(|key, old| {
            if self
                .tiles
                .get(key)
                .is_some_and(|t| t.iter().all(|p| p[3] == 0))
            {
                self.tiles.remove(key);
            }
            old.as_ref() != self.tiles.get(key)
        });
        before
    }

    pub fn clear(&mut self) -> Before {
        std::mem::take(&mut self.tiles)
            .into_iter()
            .map(|(key, t)| (key, Some(t)))
            .collect()
    }

    pub fn swap(&mut self, key: Coord, prev: &mut Option<Pixels>) {
        *prev = if let Some(tile) = prev.take() {
            self.tiles.insert(key, tile)
        } else {
            self.tiles.remove(&key)
        };
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn surface() -> Surface {
        Surface::new(RgbaImage::from_pixel(131, 89, image::Rgba([0, 80, 180, 0])))
    }
    #[test]
    fn paint_alpha_coverage_and_hidden_rgb() {
        let mut s = surface();
        let mut stepped = surface();
        let b = Brush {
            ink: Some([255, 120, 0]),
            strength: 0.5,
            radius: 9.,
            hardness: 0.6,
            erase: false,
        };
        s.line(pos2(-1., 80.), pos2(134., 80.), b);
        for x in -1..134 {
            stepped.line(pos2(x as f32, 80.), pos2(x as f32 + 1., 80.), b);
        }
        s.finish();
        stepped.finish();
        assert_eq!(s.paint.tiles, stepped.paint.tiles);
        let snapshot = s.export();
        let img = decode(&snapshot.png().unwrap()).unwrap();
        assert_eq!(img.get_pixel(130, 80).0, [128, 100, 90, 0]);
        s.transform(|_| 0);
        let p = pos2(130., 80.);
        s.line(p, p, Brush { erase: true, ..b });
        s.finish();
        assert_eq!(
            decode(&s.export().png().unwrap())
                .unwrap()
                .get_pixel(130, 80)
                .0,
            [64, 90, 135, 255]
        );
        s.history(false);
        s.history(false);
        assert_eq!(s.export().png().unwrap(), snapshot.png().unwrap());
        s.clear_paint();
        assert_eq!(decode(&s.export().png().unwrap()).unwrap(), *s.source);
        s.history(false);
        assert_eq!(s.export().png().unwrap(), snapshot.png().unwrap());
        s.history(true);
        assert!(s.paint.tiles.is_empty());
        s.line(p, p, Brush { erase: true, ..b });
        s.finish();
        assert!(s.paint.tiles.is_empty());
    }
    #[test]
    fn paint_opaque_overlap_composes_once_per_stroke() {
        let mut s = surface();
        let p = pos2(65., 63.);
        let b = Brush {
            ink: Some([255, 0, 0]),
            ..Default::default()
        };
        s.line(p, p, b);
        s.finish();
        for _ in 0..20 {
            s.line(
                p,
                p,
                Brush {
                    ink: Some([0, 0, 255]),
                    strength: 0.5,
                    ..b
                },
            );
        }
        s.finish();
        assert_eq!(s.paint.tiles[&(64, 0)][63 * TILE + 1], [127, 0, 128, 255]);
        let png = s.export().png().unwrap();
        s.visible = Visible {
            paint: false,
            base: false,
            mask: false,
            tint: Tint::Negative,
        };
        s.refresh(0, 0, s.width, s.height);
        assert_eq!(s.export().png().unwrap(), png);
        assert_eq!(s.pixels.pixels()[63 * s.width + 65], C::from_gray(57));
    }
}

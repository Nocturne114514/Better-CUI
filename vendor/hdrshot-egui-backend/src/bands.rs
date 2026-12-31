//! Better-CUI 的分行直绘。所有采样坐标仍相对于完整窗口，只有写入地址相对条带。
//! 每个工作线程按原始图元顺序画自己的一段完整行，不需要像素锁或额外的合成图层。
use super::*;
use egui::{ClippedPrimitive, epaint::Primitive};
use rayon_core::{ThreadPool, ThreadPoolBuilder};
use std::sync::OnceLock;

const MAX_WORKERS: usize = 6;

/// 限制线程数量，避免和推理后端争用整台机器。进程共用一个池，创建失败时回到单线程。
pub(super) fn pool() -> Option<&'static ThreadPool> {
    static POOL: OnceLock<Option<ThreadPool>> = OnceLock::new();
    POOL.get_or_init(|| {
        let count = std::thread::available_parallelism()
            .ok()?
            .get()
            .min(MAX_WORKERS);
        if count < 2 {
            return None;
        }
        ThreadPoolBuilder::new()
            .num_threads(count)
            .thread_name(|i| std::format!("cpu-paint-{i}"))
            .build()
            .ok()
    })
    .as_ref()
}

/// 每 32 个连续三角形存一个物理 Y 区间。索引不排序，混合顺序与矩形识别保持不变。
pub(crate) const BLOCK: usize = 32 * 3;

struct Batch {
    blocks: Range<usize>,
    index: usize,
    clip: egui::Rect,
    top: f32,
    bottom: f32,
    low_precision: bool,
}

/// 按实际绘制用的顶点、纹理编号、索引和裁剪框精确比较。不以哈希作为复用依据。
/// 非网格指令在这条 CPU 路径中均被跳过，遇到未知图元仍保守地标为变化。
fn same(a: &ClippedPrimitive, b: &ClippedPrimitive) -> bool {
    a.clip_rect == b.clip_rect
        && matches!((&a.primitive,&b.primitive),
        (Primitive::Mesh(x), Primitive::Mesh(y)) if x==y)
}

/// 跟踪待重画的条带。顶点已由 scale_mesh 换算成物理像素，只有裁剪框
/// 仍是逻辑坐标。边界留一行，覆盖矩形取整和三角形子像素量化。
struct Damage<'a> {
    dirty: &'a mut [bool],
    scale: f32,
    rows: usize,
}

impl Damage<'_> {
    fn span(&mut self, clip: egui::Rect, min: f32, max: f32) {
        let top = (min - 1.).max((clip.min.y * self.scale).floor());
        let bottom = (max + 1.).min((clip.max.y * self.scale).ceil());
        if top < bottom {
            let start = (top.floor() as usize / self.rows).min(self.dirty.len());
            let end = (bottom.ceil() as usize)
                .div_ceil(self.rows)
                .min(self.dirty.len());
            self.dirty[start..end].fill(true);
        }
    }

    fn whole(&mut self, job: &ClippedPrimitive) {
        let Primitive::Mesh(mesh) = &job.primitive else {
            self.dirty.fill(true);
            return;
        };
        let bounds = mesh.calc_bounds();
        self.span(job.clip_rect, bounds.min.y, bounds.max.y);
    }

    /// 同一批图形可能覆盖整窗。只标记变化三角形的新旧位置，保持原绘制顺序。
    /// 这里按索引展开比较实际顶点，插入控件导致后续索引整体平移时仍能复用。
    fn pair(&mut self, a: &ClippedPrimitive, b: &ClippedPrimitive) {
        if same(a, b) {
            return;
        }
        let (Primitive::Mesh(x), Primitive::Mesh(y)) = (&a.primitive, &b.primitive) else {
            self.dirty.fill(true);
            return;
        };
        let bx = x.calc_bounds();
        let by = y.calc_bounds();
        let clip = a.clip_rect;
        // 光栅器按整批尺寸选择 2 或 8 位子像素精度。移动屏幕外的顶点也可能
        // 改变屏幕内未动三角形的边界，不能只比较发生移动的顶点。
        if clip != b.clip_rect
            || x.texture_id != y.texture_id
            || low_precision(bx.size()) != low_precision(by.size())
            || (bx.height() <= self.rows as f32 && by.height() <= self.rows as f32)
        {
            self.span(clip, bx.min.y, bx.max.y);
            self.span(b.clip_rect, by.min.y, by.max.y);
            return;
        }

        let n = x.indices.len() / 3;
        let m = y.indices.len() / 3;
        let equal = |i: usize, j: usize| {
            (0..3).all(|k| {
                x.vertices[x.indices[3 * i + k] as usize]
                    == y.vertices[y.indices[3 * j + k] as usize]
            })
        };
        let mut mark = |mesh: &egui::Mesh, index: usize| {
            let at = |k: usize| mesh.vertices[mesh.indices[3 * index + k] as usize].pos.y;
            let (u, v, w) = (at(0), at(1), at(2));
            self.span(clip, u.min(v).min(w), u.max(v).max(w));
        };
        // 矩形识别向前读一个三角形，且仅在后面还有第三个三角形时启用。
        // 因此变化处要带上前一个，纯尾部增删还需带上倒数第二个。向后连锁
        // 配对只能消费边界内的三角形，已标记的范围覆盖这些被消费的像素。
        if n == m {
            for i in 0..n {
                if !equal(i, i) {
                    if i > 0 {
                        mark(x, i - 1);
                        mark(y, i - 1);
                    }
                    mark(x, i);
                    mark(y, i);
                }
            }
        } else {
            let common = n.min(m);
            let prefix = (0..common).take_while(|&i| equal(i, i)).count();
            let suffix = (0..common - prefix)
                .take_while(|&k| equal(n - 1 - k, m - 1 - k))
                .count();
            let start = prefix.saturating_sub(if prefix == common { 2 } else { 1 });
            for i in start..n - suffix {
                mark(x, i);
            }
            for i in start..m - suffix {
                mark(y, i);
            }
        }
    }
}

/// 精度阈值同时用于实际绘制和增量失效判断。
fn low_precision(size: Vec2) -> bool {
    size.max_elem() > 4096.
}

/// 删掉或移走的图元同样要重画旧位置。带内从透明底开始重放全部相交图元，
/// 所以错层、半透明背景、鼠标高亮消失都不会留下上一帧的颜色。
fn dirty_rows(
    previous: &[ClippedPrimitive],
    current: &[ClippedPrimitive],
    delta: &egui::TexturesDelta,
    scale: f32,
    rows: usize,
    dirty: &mut [bool],
) {
    let mut damage = Damage { dirty, scale, rows };
    // 纹理先更新、绘制后才释放。局部上传可能影响双线性采样邻域，
    // 保守覆盖该编号的全部引用，包括网格共同前后缀中的所有缩略图。
    if !delta.set.is_empty() {
        for job in current {
            if let Primitive::Mesh(m) = &job.primitive
                && delta.set.contains_key(&m.texture_id)
            {
                damage.whole(job);
            }
        }
    }
    if previous.len() == current.len() {
        for (a, b) in previous.iter().zip(current) {
            if damage.dirty.iter().all(|&d| d) {
                break;
            }
            damage.pair(a, b);
        }
    } else {
        // 增删文字选区等图元时，共同前后缀可跳过，中段相对顺序可能完全改变。
        let prefix = previous
            .iter()
            .zip(current)
            .take_while(|(a, b)| same(a, b))
            .count();
        let (a, b) = (&previous[prefix..], &current[prefix..]);
        let suffix = a
            .iter()
            .rev()
            .zip(b.iter().rev())
            .take_while(|(x, y)| same(x, y))
            .count();
        for item in a[..a.len() - suffix].iter().chain(&b[..b.len() - suffix]) {
            damage.whole(item);
        }
    }
}

/// 可选的逐带后处理。输入为条带首行在窗口内的物理行号和对应 RGBA 切片。
/// 它只在已清空并重新光栅化的行上执行。调用者提供非网格图层失效的行区间，
/// 例如笔刷轮廓的旧位置和新位置。图层整体失效时应放弃 previous。
pub struct BandFinish<'a> {
    pub draw: &'a (dyn Fn(usize, &mut [[u8; 4]]) + Sync),
    pub damage: &'a [Range<usize>],
}

impl EguiSoftwareRender {
    /// 独占这一帧的网格，原地换算成物理像素。调用方若需重复绘制，应先保留副本。
    /// previous 仅在目标仍保留上一帧、尺寸与 DPI 及打包方式均未改变时可提供。
    /// 如果上帧使用的纹理在绘制后被释放，调用者须丢弃上帧网格。
    /// 返回直绘实际刷新的行数。其他路径返回 None，调用方必须丢弃上一帧网格。
    /// 完整绘制时清空整个 RGBA 缓冲区。小窗沿用串行直绘，超大网格保留先裁剪再混合的语义。
    /// finish 可在原地合成位图并打包窗口颜色。离屏截图传入 None。
    pub fn render_bands(
        &mut self,
        buffer: &mut BufferMutRef<'_>,
        jobs: &mut [egui::ClippedPrimitive],
        delta: &egui::TexturesDelta,
        scale: f32,
        finish: Option<&BandFinish<'_>>,
        previous: Option<&[ClippedPrimitive]>,
    ) -> Option<usize> {
        let (w, h) = (buffer.width, buffer.height);
        if self.cacheing_enabled
            && let Some(pool) = pool()
        {
            self.render_to_canvas(w, h, jobs, delta, scale);
            // 缓存路径在透明背景上混合一次等价于直接复制。未占用瓦片可能保留
            // 上帧的数据，必须显式清零。最后一行和一列瓦片不一定有完整的 64 像素。
            let masks = &self.dirty_tiles;
            let columns = self.tiles_dim[0];
            let src = &self.canvas.data;
            pool.scope(|scope| {
                for (ty, data) in buffer.data.chunks_mut(w * TILE_SIZE).enumerate() {
                    scope.spawn(move |_| {
                        let start = ty * TILE_SIZE * w;
                        for (y, row) in data.chunks_mut(w).enumerate() {
                            for (tx, dst) in row.chunks_mut(TILE_SIZE).enumerate() {
                                if masks[ty * columns + tx] & Self::OCCUPIED_TILE_MASK == 0 {
                                    dst.fill([0; 4]);
                                } else {
                                    let offset = start + y * w + tx * TILE_SIZE;
                                    dst.copy_from_slice(&src[offset..offset + dst.len()]);
                                }
                            }
                        }
                        if let Some(f) = finish {
                            (f.draw)(ty * TILE_SIZE, data);
                        }
                    });
                }
            });
            return None;
        }
        // 小尺寸窗口中的单张大图也可能占满可见区域。只检查四顶点图片，
        // 保留纯控件小窗口的串行路径，避免为小图标、文字和离屏纹理唤醒线程池。
        let large_preview = || {
            w * h >= 128_000
                && jobs.iter().any(|job| {
                    let Primitive::Mesh(mesh) = &job.primitive else {
                        return false;
                    };
                    if mesh.texture_id == egui::TextureId::default()
                        || mesh.vertices.len() != 4
                        || mesh.indices.len() != 6
                    {
                        return false;
                    }
                    let visible = (mesh.calc_bounds().intersect(job.clip_rect) * scale).intersect(
                        egui::Rect::from_min_size(egui::Pos2::ZERO, vec2(w as f32, h as f32)),
                    );
                    visible.is_positive() && visible.area() >= 128_000.
                })
        };
        let Some(pool) =
            (!self.cacheing_enabled && h >= 128 && (w * h >= 320_000 || large_preview()))
                .then(pool)
                .flatten()
        else {
            buffer.data.fill([0; 4]);
            self.render(buffer, jobs, delta, scale);
            if let Some(f) = finish {
                (f.draw)(0, buffer.data);
            }
            return None;
        };
        self.set_textures(delta);
        self.target_size = vec2(w as f32, h as f32);
        let mut batches = Vec::with_capacity(jobs.len());
        // 一帧共用一块连续内存。静止画面可能只有光标变化，通常无需为它建索引。
        let mut blocks = Vec::new();
        let build_index = self.index_blocks && previous.is_none();
        for (index, job) in jobs.iter_mut().enumerate() {
            let egui::epaint::Primitive::Mesh(mesh) = &mut job.primitive else {
                continue;
            };
            if mesh.vertices.is_empty() || mesh.indices.is_empty() {
                continue;
            }
            let clip = egui::Rect {
                min: job.clip_rect.min * scale,
                max: job.clip_rect.max * scale,
            };
            let mut min = Vec2::splat(f32::MAX);
            let mut max = Vec2::splat(-f32::MAX);
            let start = blocks.len();
            let indexed = build_index && mesh.indices.len() >= BLOCK * 4;
            self.scale_mesh(
                scale,
                mesh,
                &mut min,
                &mut max,
                indexed.then_some(&mut blocks),
            );
            // 四舍五入和亚像素量化前保留一行余量。矩形和三角形仍进行各自的精确裁剪。
            let top = (min.y - 1.).max(clip.min.y.floor());
            let bottom = (max.y + 1.).min(clip.max.y.ceil());
            if bottom > 0. && top < h as f32 && top < bottom {
                batches.push(Batch {
                    blocks: start..blocks.len(),
                    index,
                    clip,
                    top,
                    bottom,
                    low_precision: low_precision(max - min),
                });
            }
        }

        // 双倍分区让先结束的线程可继续领取密集区域。作用域结束前不释放纹理。
        let rows = h.div_ceil(pool.current_num_threads() * 2).max(48);
        let textures = &self.textures;
        let simd = self.simd_impl;
        let optimize = self.allow_raster_opt;
        let rects = self.convert_tris_to_rects;
        let jobs = &*jobs;
        let mut dirty = [false; MAX_WORKERS * 2]; // 每个工作线程最多两个条带。
        let dirty = &mut dirty[..h.div_ceil(rows)];
        if let Some(old) = previous {
            dirty_rows(old, jobs, delta, scale, rows, dirty);
            if let Some(f) = finish {
                for range in f.damage {
                    let start = range.start.min(h) / rows;
                    let end = range.end.min(h).div_ceil(rows);
                    if !range.is_empty() && start < end {
                        dirty[start..end].fill(true);
                    }
                }
            }
        } else {
            dirty.fill(true);
        }
        let paint = |i: usize, pixels: &mut [[u8; 4]]| {
            pixels.fill([0; 4]);
            let first = i * rows;
            let end = first + pixels.len() / w;
            let mut band = BufferMutRef::new(pixels, w, end);
            band.first_row = first;
            for b in &batches {
                if b.bottom <= first as f32 || b.top >= end as f32 {
                    continue;
                }
                let draw = if b.low_precision {
                    draw_egui_mesh::<2>
                } else {
                    draw_egui_mesh::<8>
                };
                let Primitive::Mesh(mesh) = &jobs[b.index].primitive else {
                    unreachable!()
                };
                draw(
                    simd,
                    textures,
                    &mut band,
                    &b.clip,
                    mesh,
                    Vec2::ZERO,
                    optimize,
                    rects,
                    &blocks[b.blocks.clone()],
                );
            }
            if let Some(f) = finish {
                (f.draw)(first, pixels);
            }
        };
        let count = dirty.iter().filter(|&&v| v).count();
        let mut refreshed = 0;
        // 无变化时连线程池也无需唤醒。仅光标等单带变化直接在 UI 线程完成。
        if count == 1 {
            let i = dirty.iter().position(|&v| v).unwrap();
            refreshed = rows.min(h - i * rows);
            paint(
                i,
                &mut buffer.data[w * i * rows..w * (i * rows + refreshed)],
            );
        } else if count > 1 {
            pool.scope(|s| {
                for (i, pixels) in buffer.data.chunks_mut(w * rows).enumerate() {
                    if dirty[i] {
                        refreshed += pixels.len() / w;
                        let paint = &paint;
                        s.spawn(move |_| paint(i, pixels));
                    }
                }
            });
        }
        self.free_textures(delta);
        Some(refreshed)
    }
}

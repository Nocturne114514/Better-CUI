//! 对八个连续目标像素做垂直插值。水平结果仍有 8 位小数，最后一步才取整。
//! 运行时分派只覆盖完整的块，行尾与无 AVX2 的平台共用标量路径。
use super::Wide;
use std::arch::x86_64::*;

/// 计算四个像素的 RGBA，输出为 16 位无符号整数。输入中的每个通道在
/// 0..=65280，先翻转符号位使其可用有符号乘加，再在累加值里补回偏移。
#[inline]
#[target_feature(enable = "avx2")]
fn interpolate(a: __m256i, b: __m256i, weights: __m256i) -> __m256i {
    let sign = _mm256_set1_epi16(i16::MIN);
    let a = _mm256_xor_si256(a, sign);
    let b = _mm256_xor_si256(b, sign);
    let bias = _mm256_set1_epi32((32768 * 256) + 32768);
    let round = |pairs| {
        let sum = _mm256_madd_epi16(pairs, weights);
        _mm256_srli_epi32::<16>(_mm256_add_epi32(sum, bias))
    };
    _mm256_packus_epi32(
        round(_mm256_unpacklo_epi16(a, b)),
        round(_mm256_unpackhi_epi16(a, b)),
    )
}

/// 源已经预乘透明度，只有背景乘以 (255-alpha)。对 0..=65025 的乘积，
/// (n+128+((n+128)>>8))>>8 与 (n+127)/255 相等，可免除向量整数除法。
#[inline]
#[target_feature(enable = "avx2")]
fn over(src: __m256i, bg: __m256i) -> __m256i {
    let select = _mm256_setr_epi8(
        3, 3, 3, 3, 7, 7, 7, 7, 11, 11, 11, 11, 15, 15, 15, 15, 3, 3, 3, 3, 7, 7, 7, 7, 11, 11, 11,
        11, 15, 15, 15, 15,
    );
    let inverse = _mm256_xor_si256(_mm256_shuffle_epi8(src, select), _mm256_set1_epi8(-1));
    let zero = _mm256_setzero_si256();
    let scale = |rgb, factor| {
        let n = _mm256_add_epi16(_mm256_mullo_epi16(rgb, factor), _mm256_set1_epi16(128));
        _mm256_srli_epi16::<8>(_mm256_add_epi16(n, _mm256_srli_epi16::<8>(n)))
    };
    let delta = _mm256_packus_epi16(
        scale(
            _mm256_unpacklo_epi8(bg, zero),
            _mm256_unpacklo_epi8(inverse, zero),
        ),
        scale(
            _mm256_unpackhi_epi8(bg, zero),
            _mm256_unpackhi_epi8(inverse, zero),
        ),
    );
    _mm256_or_si256(_mm256_adds_epu8(src, delta), _mm256_set1_epi32(-16777216))
}

/// 调用方须用运行时检测确认 AVX2 可用。数组类型约束每次访存的长度。
#[target_feature(enable = "avx2")]
pub(super) unsafe fn rows(dst: &mut [[[u8; 4]; 8]], a: &[[Wide; 8]], b: &[[Wide; 8]], fy: u32) {
    let weights = _mm256_set1_epi32(((fy << 16) | (256 - fy)) as i32);
    let alpha = _mm256_set1_epi32(-16777216);
    for ((out, a), b) in dst.iter_mut().zip(a).zip(b) {
        // SAFETY: 一组 8 个 Wide 恰为 64 字节，分别从第 0 和第 4 个元素读取 32 字节。
        // out 独占 8 个 RGBA 像素 (32 字节)，loadu/storeu 无需额外对齐。
        unsafe {
            let first = interpolate(
                _mm256_loadu_si256(a.as_ptr().cast()),
                _mm256_loadu_si256(b.as_ptr().cast()),
                weights,
            );
            let second = interpolate(
                _mm256_loadu_si256(a.as_ptr().add(4).cast()),
                _mm256_loadu_si256(b.as_ptr().add(4).cast()),
                weights,
            );
            // pack 在两个 128 位半区内独立执行，交换中间两对像素恢复画面次序。
            let pixels = _mm256_permute4x64_epi64::<0xd8>(_mm256_packus_epi16(first, second));
            let ptr = out.as_mut_ptr().cast::<__m256i>();
            let result = if _mm256_testc_si256(pixels, alpha) != 0 {
                pixels
            } else {
                over(pixels, _mm256_loadu_si256(ptr))
            };
            _mm256_storeu_si256(ptr, result);
        }
    }
}

/// 同一画面内所有行共用列索引和插值系数。一次处理四对相邻的 RGBA 像素。
pub(super) struct Quad {
    indices: [usize; 4],
    weights: [u16; 16],
}

impl Quad {
    pub fn new(taps: &[super::Tap; 4]) -> Self {
        // 右界的两个采样点相同，改读最后两个像素，权重置满从而只取右边。
        // 宽度为 1 的图像没有可读的相邻像素，调用方始终将其送入通用路径。
        Self {
            indices: taps.map(|t| t.hi - 1),
            weights: std::array::from_fn(|i| {
                let t = taps[i / 4];
                if t.lo == t.hi { 256 } else { t.weight as u16 }
            }),
        }
    }
}

#[inline]
fn pair(src: &[egui::Color32], i: usize) -> i64 {
    let [a, b] = src[i..].first_chunk::<2>().expect("采样列越界");
    i64::from(u32::from_le_bytes(a.to_array()))
        | (i64::from(u32::from_le_bytes(b.to_array())) << 32)
}

/// 每个 128 位半区包含两对像素。按字节重排并扩展成 16 位整数，直接计算
/// (left << 8) + (right-left)*weight。中间乘法取低 16 位就够，最终值不会超过 65280。
#[target_feature(enable = "avx2")]
pub(super) unsafe fn horizontal(out: &mut [[Wide; 4]], src: &[egui::Color32], quads: &[Quad]) {
    let left = _mm256_setr_epi8(
        0, -1, 1, -1, 2, -1, 3, -1, 8, -1, 9, -1, 10, -1, 11, -1, 0, -1, 1, -1, 2, -1, 3, -1, 8,
        -1, 9, -1, 10, -1, 11, -1,
    );
    let right = _mm256_setr_epi8(
        4, -1, 5, -1, 6, -1, 7, -1, 12, -1, 13, -1, 14, -1, 15, -1, 4, -1, 5, -1, 6, -1, 7, -1, 12,
        -1, 13, -1, 14, -1, 15, -1,
    );
    for (dst, q) in out.iter_mut().zip(quads) {
        let [a, b, c, d] = q.indices;
        let pairs = _mm256_setr_epi64x(pair(src, a), pair(src, b), pair(src, c), pair(src, d));
        let lo = _mm256_shuffle_epi8(pairs, left);
        let hi = _mm256_shuffle_epi8(pairs, right);
        // SAFETY: 权重与目标均为 16 个 u16，loadu/storeu 接受未对齐的 32 字节数组。
        unsafe {
            let weights = _mm256_loadu_si256(q.weights.as_ptr().cast());
            let delta = _mm256_mullo_epi16(_mm256_sub_epi16(hi, lo), weights);
            _mm256_storeu_si256(
                dst.as_mut_ptr().cast(),
                _mm256_add_epi16(_mm256_slli_epi16::<8>(lo), delta),
            );
        }
    }
}

/// softbuffer 按 0x00RRGGBB 接收整行，x86 小端内存顺序为 B、G、R、0。
/// 每个 128 位半区使用相同的排列，负索引将最高字节清零。
#[target_feature(enable = "avx2")]
pub(super) unsafe fn window(out: &mut [[[u8; 4]; 8]]) {
    let shuffle = _mm256_setr_epi8(
        2, 1, 0, -1, 6, 5, 4, -1, 10, 9, 8, -1, 14, 13, 12, -1, 2, 1, 0, -1, 6, 5, 4, -1, 10, 9, 8,
        -1, 14, 13, 12, -1,
    );
    for d in out {
        // SAFETY: 每次独占完整 32 字节，在同一地址先加载再写回，无对齐要求。
        unsafe {
            let rgba = _mm256_loadu_si256(d.as_ptr().cast());
            _mm256_storeu_si256(d.as_mut_ptr().cast(), _mm256_shuffle_epi8(rgba, shuffle));
        }
    }
}

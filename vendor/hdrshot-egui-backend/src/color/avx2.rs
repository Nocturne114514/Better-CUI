#![allow(unsafe_code)]

use core::ptr::write_unaligned;
use core::{arch::x86_64::*, ptr::read_unaligned};

use crate::color::sse41::Sse41Impl;
use crate::color::{GenericImpl, SelectedImpl};

type U8x4x4 = __m128i;
type U16x4x2 = __m128i;
type U16x4x4 = __m256i;

/// 八个 RGBA 像素恰好占据一个 256 位寄存器。这里只在寄存器内
/// 混合，完整八像素块和行尾按掩码补零的像素块可使用同一套运算。
#[inline]
#[target_feature(enable = "avx2")]
pub(crate) fn over_eight<const TINT: bool>(src: __m256i, dst: __m256i, tint: __m256i) -> __m256i {
    // unpack 和 pack 在两个 128 位半区内独立工作。低组是像素 0、1、4、5，
    // 高组是 2、3、6、7，直接合并就能恢复原顺序，无需跨半区交换。
    let zero = _mm256_setzero_si256();
    let mut lo = _mm256_unpacklo_epi8(src, zero);
    let mut hi = _mm256_unpackhi_epi8(src, zero);
    if TINT {
        lo = x16_div_255_approx(a16_times_b16_plus_128(lo, tint));
        hi = x16_div_255_approx(a16_times_b16_plus_128(hi, tint));
    }
    let color = if TINT {
        _mm256_packus_epi16(lo, hi)
    } else {
        src
    };
    // 使用着色后的透明度，不能把字形覆盖率与文字透明度的两次舍入合并。
    // 每个半区的两个透明度分别位于字节 6..8 和 14..16。
    // 一次字节重排即可把两个 u16 各广播到对应像素的四个通道。
    let mask =
        _mm256_broadcastsi128_si256(_mm_set_epi64x(0x0f0e_0f0e_0f0e_0f0e, 0x0706_0706_0706_0706));
    let fade = |s| _mm256_xor_si256(_mm256_set1_epi16(255), _mm256_shuffle_epi8(s, mask));
    let low = x16_div_255_approx(a16_times_b16_plus_128(
        _mm256_unpacklo_epi8(dst, zero),
        fade(lo),
    ));
    let high = x16_div_255_approx(a16_times_b16_plus_128(
        _mm256_unpackhi_epi8(dst, zero),
        fade(hi),
    ));
    _mm256_adds_epu8(color, _mm256_packus_epi16(low, high))
}

/// 纹理与字形共用的连续混合。末尾不足八个像素时以整像素为单位
/// 屏蔽无效通道，不读取临近字形、裁剪区或下一行，也不重复写入。
#[inline]
#[target_feature(enable = "avx2")]
fn over_row<const TINT: bool>(src: &[[u8; 4]], dst: &mut [[u8; 4]], tint: __m256i) {
    assert_eq!(src.len(), dst.len());
    let n = dst.len();
    let mut i = 0;
    while i + 7 < n {
        // SAFETY: 输入输出独立且等长。仅访问当前完整的 32 字节块。
        unsafe {
            let p = dst.as_mut_ptr().add(i).cast::<__m256i>();
            let s = read_unaligned(src.as_ptr().add(i).cast());
            write_unaligned(p, over_eight::<TINT>(s, read_unaligned(p), tint));
        }
        i += 8;
    }
    // 常见的 4 像素尾部恰好是一整个 128 位向量，直接读写，避免掩码存储。
    if n - i == 4 {
        // SAFETY: 两个切片各余 16 字节，补零的高半区不写回目标。
        unsafe {
            let p = dst.as_mut_ptr().add(i).cast::<__m128i>();
            let s = _mm256_zextsi128_si256(read_unaligned(src.as_ptr().add(i).cast()));
            let d = _mm256_zextsi128_si256(read_unaligned(p));
            write_unaligned(p, _mm256_castsi256_si128(over_eight::<TINT>(s, d, tint)));
        }
    } else if i < n {
        let lane = _mm256_setr_epi32(0, 1, 2, 3, 4, 5, 6, 7);
        let mask = _mm256_cmpgt_epi32(_mm256_set1_epi32((n - i) as i32), lane);
        // SAFETY: 每个 i32 正好对应一个 RGBA 像素。仅序号小于 n-i 的
        // 通道启用内存访问。两次读取和一次写入使用完全相同的掩码。
        unsafe {
            let p = dst.as_mut_ptr().add(i).cast::<i32>();
            let s = _mm256_maskload_epi32(src.as_ptr().add(i).cast(), mask);
            let d = _mm256_maskload_epi32(p, mask);
            _mm256_maskstore_epi32(p, mask, over_eight::<TINT>(s, d, tint));
        }
    }
}

#[derive(Clone, Copy)]
pub(crate) struct Avx2Impl {
    sse41: Sse41Impl,
}

impl Avx2Impl {
    /// `std::arch::is_x86_feature_detected!("avx2")` MUST be true
    /// `std::arch::is_x86_feature_detected!("sse4.1")` MUST be true
    pub(crate) const unsafe fn new() -> Self {
        Self {
            sse41: unsafe { Sse41Impl::new() },
        }
    }
}

impl Avx2Impl {
    #[inline]
    #[target_feature(enable = "avx2")]
    fn dispatch_avx2<R>(self, f: impl FnOnce(Self) -> R) -> R {
        f(self)
    }

    // https://www.lgfae.com/posts/2025-09-01-AlphaBlendWithSIMD.html
    /// dst[i] = blend(src[i], dst[i]) // As unorm
    /// blend fn is (ONE, ONE_MINUS_SRC_ALPHA)
    #[target_feature(enable = "avx2")]
    fn egui_blend_u8_slice_avx2(self, src: &[[u8; 4]], dst: &mut [[u8; 4]]) {
        over_row::<false>(src, dst, _mm256_setzero_si256());
    }

    // https://www.lgfae.com/posts/2025-09-01-AlphaBlendWithSIMD.html
    /// dst[i] = blend(src[i], dst[i]) // As unorm
    /// blend fn is (ONE, ONE_MINUS_SRC_ALPHA)
    #[target_feature(enable = "avx2")]
    fn egui_blend_u8_slice_one_src_tinted_fn_avx2(
        self,
        src: [u8; 4],
        mut tint_fn: impl FnMut() -> [u8; 4],
        dst: &mut [[u8; 4]],
    ) {
        let n = dst.len();
        if n == 0 {
            return;
        }

        let src8 = _mm_set1_epi32(i32::from_le_bytes(src));
        let src16 = x8_zeroextend16(src8);

        let mut i = 0usize;
        while i + 3 < n {
            // Load 4 tint values
            let tint_a = i32::from_le_bytes(tint_fn());
            let tint_b = i32::from_le_bytes(tint_fn());
            let tint_c = i32::from_le_bytes(tint_fn());
            let tint_d = i32::from_le_bytes(tint_fn());
            let tint8: U8x4x4 = _mm_set_epi32(tint_d, tint_c, tint_b, tint_a);
            let tint16: U16x4x4 = x8_zeroextend16(tint8);

            // Load 4 dst pixels
            let dst_ptr = unsafe { dst.as_mut_ptr().add(i) }.cast::<__m128i>();
            let dst8: U8x4x4 = unsafe { read_unaligned(dst_ptr) };
            let dst16 = x8_zeroextend16(dst8);

            // src_tinted = (src16 * vert16 + 128) * 257 >> 16  (rounded /255)
            let src_tinted16 = x16_div_255_approx(a16_times_b16_plus_128(src16, tint16));
            let src_tinted8 = x16_pack8(src_tinted16);

            let dst8 = egui_blend_4_u16x4(src_tinted8, src_tinted16, dst16);

            unsafe { write_unaligned(dst_ptr, dst8) };
            i += 4;
        }

        // Tail: handle the last pixels (if any) in scalar
        while i < n {
            dst[i] = self.egui_blend_u8(self.unorm_mult4x4(src, tint_fn()), dst[i]);
            i += 1;
        }
    }

    #[target_feature(enable = "avx2")]
    fn egui_blend_u8_slice_tinted_avx2(self, src: &[[u8; 4]], tint: [u8; 4], dst: &mut [[u8; 4]]) {
        let tint8 = _mm_set1_epi32(i32::from_le_bytes(tint));
        over_row::<true>(src, dst, x8_zeroextend16(tint8));
    }

    #[target_feature(enable = "avx2")]
    fn egui_blend_u8_slice_one_src_avx2(self, src: [u8; 4], dst: &mut [[u8; 4]]) {
        let n = dst.len();
        if n == 0 {
            return;
        }

        let a = src[3];

        let alpha = src[3] as i32;
        let alpha_compl = 0xFF ^ alpha;

        // (255 - a) in all u16 lanes
        let alpha_compl16 = _mm256_set1_epi16(alpha_compl as i16);

        let mut i = 0;
        if a == 0 {
            // Only need to saturating_add src to dst. We can do 8 at a time in this case.
            let src8 = _mm256_set1_epi32(i32::from_le_bytes(src));
            while i + 7 < n {
                let dst_ptr = unsafe { dst.as_mut_ptr().add(i) }.cast::<__m256i>();
                let dst8 = unsafe { read_unaligned(dst_ptr) };
                let dst8 = _mm256_adds_epu8(dst8, src8);
                unsafe { write_unaligned(dst_ptr, dst8) };
                i += 8;
            }
        } else {
            let src8 = _mm_set1_epi32(i32::from_le_bytes(src));
            let solid = _mm256_set1_epi32(i32::from_le_bytes(src));
            let zero = _mm256_setzero_si256();
            // 面板和节点底色整行共享一个透明度，避免按像素广播。
            while i + 7 < n {
                // SAFETY: 循环条件保证余下至少 32 字节，且连续写入不越过本行。
                unsafe {
                    let p = dst.as_mut_ptr().add(i).cast::<__m256i>();
                    let d = read_unaligned(p);
                    let low = x16_div_255_approx(a16_times_b16_plus_128(
                        _mm256_unpacklo_epi8(d, zero),
                        alpha_compl16,
                    ));
                    let high = x16_div_255_approx(a16_times_b16_plus_128(
                        _mm256_unpackhi_epi8(d, zero),
                        alpha_compl16,
                    ));
                    write_unaligned(p, _mm256_adds_epu8(solid, _mm256_packus_epi16(low, high)));
                }
                i += 8;
            }
            while i + 3 < n {
                // Load 4 dst pixels
                let dst_ptr = unsafe { dst.as_mut_ptr().add(i) }.cast::<__m128i>();
                let dst8: U8x4x4 = unsafe { read_unaligned(dst_ptr) };
                let dst16 = x8_zeroextend16(dst8);

                // dst * alpha_compl + 0x0080008000800080
                let res16 = a16_times_b16_plus_128(dst16, alpha_compl16);
                let res16 = x16_div_255_approx(res16);
                let dst8 = x16_pack8(res16);

                // dst.saturating_add(src)
                let dst8 = a8_saturatingadd_b8(dst8, src8);

                unsafe { write_unaligned(dst_ptr, dst8) };
                i += 4;
            }
        }

        while i < n {
            dst[i] = self.egui_blend_u8(src, dst[i]);
            i += 1;
        }
    }
}

impl SelectedImpl for Avx2Impl {
    #[inline]
    fn dispatch<R>(self, f: impl FnOnce(Self) -> R) -> R {
        unsafe { self.dispatch_avx2(f) }
    }

    #[inline]
    fn egui_blend_u8_slice(self, src: &[[u8; 4]], dst: &mut [[u8; 4]]) {
        unsafe { self.egui_blend_u8_slice_avx2(src, dst) }
    }

    #[inline]
    fn egui_blend_u8_slice_one_src_tinted_fn(
        self,
        src: [u8; 4],
        tint_fn: impl FnMut() -> [u8; 4],
        dst: &mut [[u8; 4]],
    ) {
        unsafe { self.egui_blend_u8_slice_one_src_tinted_fn_avx2(src, tint_fn, dst) }
    }

    #[inline]
    fn egui_blend_u8_slice_tinted(self, src: &[[u8; 4]], tint: [u8; 4], dst: &mut [[u8; 4]]) {
        unsafe { self.egui_blend_u8_slice_tinted_avx2(src, tint, dst) }
    }

    #[inline]
    fn egui_blend_u8_slice_one_src(self, src: [u8; 4], dst: &mut [[u8; 4]]) {
        unsafe { self.egui_blend_u8_slice_one_src_avx2(src, dst) }
    }

    #[inline]
    fn egui_blend_u8(self, src: [u8; 4], dst: [u8; 4]) -> [u8; 4] {
        self.sse41.egui_blend_u8(src, dst)
    }

    #[inline]
    fn unorm_mult4x4(self, a: [u8; 4], b: [u8; 4]) -> [u8; 4] {
        GenericImpl.unorm_mult4x4(a, b)
    }
}

/// src_u8x4x4 should have four 8 bit per channel rgba samples stored in the low bits
/// src_u16x4x4 should have four 16 bit per channel rgba samples
/// dst_u16x4x4 should have four 16 bit per channel rgba samples
#[inline]
#[target_feature(enable = "avx2")]
fn egui_blend_4_u16x4(src8: __m128i, src16: __m256i, dst16: __m256i) -> __m128i {
    let ones_u16x4x4 = _mm256_set1_epi16(0x00FF);

    // Broadcast alpha within each pixel's 4 lanes
    let a_broadcast_lo = _mm256_shufflelo_epi16(src16, 0b11111111);
    let a_broadcast = _mm256_shufflehi_epi16(a_broadcast_lo, 0b11111111);

    // simd_alpha_compl = 255 - A for each lane, per pixel
    let simd_alpha_compl = _mm256_xor_si256(ones_u16x4x4, a_broadcast);

    // dst * alpha_compl + 0x0080008000800080
    let res16 = a16_times_b16_plus_128(dst16, simd_alpha_compl);
    let res16 = x16_div_255_approx(res16);
    let dst8 = x16_pack8(res16);

    a8_saturatingadd_b8(dst8, src8)
}

/// a.saturating_add(b)
#[inline]
#[target_feature(enable = "avx2")]
fn a8_saturatingadd_b8(a: U8x4x4, b: U8x4x4) -> U8x4x4 {
    _mm_adds_epu8(a, b)
}

/// x as u16
#[inline]
#[target_feature(enable = "avx2")]
fn x8_zeroextend16(x: U8x4x4) -> U16x4x4 {
    _mm256_cvtepu8_epi16(x)
}

/// a + b + 128
#[inline]
#[target_feature(enable = "avx2")]
fn a16_times_b16_plus_128(a: U16x4x4, b: U16x4x4) -> U16x4x4 {
    let mul = _mm256_mullo_epi16(a, b);
    _mm256_add_epi16(mul, _mm256_set1_epi16(128))
}

/// Fast approximation of x / 255
/// ((x >> 8) + x) >> x
#[inline]
#[target_feature(enable = "avx2")]
fn x16_div_255_approx(x: U16x4x4) -> U16x4x4 {
    // This mulhi is equivalent to the ((x >> 8) + x) >> 8 operation
    //                              1           256     1            257
    // ((x >> 8) + x) >> 8 = (x + x---)/256 = (x--- + x---)/256 = (x-----) = x*257 >> 16
    //                             256          256    256          65536
    _mm256_mulhi_epu16(x, _mm256_set1_epi16(257))
}

// Converts packed 16-bit integers from `x` to packed 8-bit integers using unsigned saturation.
#[inline]
#[target_feature(enable = "avx2")]
fn x16_pack8(x: U16x4x4) -> U8x4x4 {
    let hi: U16x4x2 = _mm256_extracti128_si256(x, 1);
    let lo: U16x4x2 = _mm256_castsi256_si128(x);
    _mm_packus_epi16(lo, hi)
}

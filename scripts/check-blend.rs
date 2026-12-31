//! 独立编译同一份像素混合代码，不启动窗口或线程池，便于对比修改前后的耗时。
//! 只引入本地光栅器的颜色模块和它用到的向量定义，不依赖私有测试输入。
#![allow(dead_code)]
#[path = "../vendor/hdrshot-egui-backend/src/color/mod.rs"]
mod color;
#[path = "../vendor/hdrshot-egui-backend/src/math/vec4.rs"]
pub mod vec4;
pub mod math {
    pub use crate::vec4;
}

use color::{GenericImpl, SelectedImpl};
use std::{hint::black_box, time::Instant};
type Pixel = [u8; 4];

fn samples(n: usize) -> Vec<Pixel> {
    let mut x = 23u32;
    (0..n)
        .map(|_| {
            x = x.wrapping_mul(1664525).wrapping_add(1013904223);
            x.to_le_bytes()
        })
        .collect()
}

/// 覆盖 0 至 255 的所有透明度以及全部尾部长度。在行前后保留哨兵，
/// 并错开输入和输出的地址。非预乘合法范围以外的通道也要做饱和加法。
fn compare(simd: impl SelectedImpl) {
    let src = samples(320);
    let mut seed = src.clone();
    seed.reverse();
    let mut count = 0;
    for alpha in 0..=255u8 {
        let tint = [alpha.wrapping_mul(59), 0, 255, alpha];
        for n in (0..=33).chain([63, 64, 65, 255, 256, 257]) {
            let offset = 1 + usize::from(alpha % 8);
            let dst = offset..offset + n;
            let input = &src[10 - offset..10 - offset + n];
            for mode in 0..3 {
                let mut expected = seed.clone();
                let mut actual = seed.clone();
                let a = &mut actual[dst.clone()];
                let e = &mut expected[dst.clone()];
                match mode {
                    0 => {
                        GenericImpl.egui_blend_u8_slice_one_src(tint, e);
                        simd.egui_blend_u8_slice_one_src(tint, a);
                    }
                    1 => {
                        GenericImpl.egui_blend_u8_slice_tinted(input, tint, e);
                        simd.egui_blend_u8_slice_tinted(input, tint, a);
                    }
                    _ => {
                        GenericImpl.egui_blend_u8_slice(input, e);
                        simd.egui_blend_u8_slice(input, a);
                    }
                }
                assert!(expected == actual, "alpha={alpha} n={n} mode={mode}");
                count += 1;
            }
        }
    }
    println!("blend_exact={count} guards=match");
}

/// 热行微测只用于定位颜色运算的变化。实际帧的布局、内存带宽和窗口提交另测。
fn measure(simd: impl SelectedImpl) {
    for (mode, n) in [
        ("panel", 2160),
        ("panel", 153),
        ("glyph", 11),
        ("glyph", 20),
        ("glyph", 32),
        ("bitmap", 1920),
    ] {
        let src = samples(n);
        let mut dst = src.clone();
        let loops = 2_000_000 / n;
        let mut times = vec![];
        let tint = [26, 29, 32, 175];
        for _ in 0..11 {
            let start = Instant::now();
            for _ in 0..loops {
                let d = black_box(dst.as_mut_slice());
                match mode {
                    "panel" => simd.egui_blend_u8_slice_one_src(black_box(tint), d),
                    "glyph" => simd.egui_blend_u8_slice_tinted(black_box(&src), black_box(tint), d),
                    _ => simd.egui_blend_u8_slice(black_box(&src), d),
                }
            }
            times.push(start.elapsed().as_nanos() as f64 / (n * loops) as f64);
            black_box(&dst);
        }
        times.sort_by(f64::total_cmp);
        println!("{mode} width={n} median_ns_per_pixel={:.4}", times[5]);
    }
}
fn main() {
    for &implementation in color::available_instrs() {
        println!("path={implementation}");
        dispatch_simd_impl!(implementation, |simd| {
            compare(simd);
            if implementation.to_string() == "Avx2" {
                measure(simd);
            }
        });
    }
}

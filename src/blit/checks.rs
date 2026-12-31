//! 固定输入同时驱动旧算法、通用双行缓存和自动向量分派。比较完整帧缓冲，
//! 因而也能发现越过裁剪范围的写入、播放线消失或透明通道被重复预乘。
use super::*;
use egui::{pos2, vec2};

fn pattern(w: usize, h: usize, alpha: bool) -> Arc<ColorImage> {
    let mut img = ColorImage::filled([w, h], Color32::BLACK);
    for (i, p) in img.pixels_mut().iter_mut().enumerate() {
        let n = (i as u32).wrapping_mul(0x9e3779b9).rotate_left(11);
        let [r, g, b, a] = n.to_le_bytes();
        // egui 还允许颜色值大于 alpha 的加色像素，不能把 alpha=0 一律当空白。
        *p = if alpha && i % 11 == 0 {
            Color32::from_rgba_premultiplied(r, g, b, 0)
        } else if alpha {
            Color32::from_rgba_unmultiplied(r, g, b, a)
        } else {
            Color32::from_rgb(r, g, b)
        };
    }
    Arc::new(img)
}

fn equal(got: &[[u8; 4]], expected: &[[u8; 4]], tag: &str) {
    if let Some((i, (a, b))) = got
        .iter()
        .zip(expected)
        .enumerate()
        .find(|(_, pair)| pair.0 != pair.1)
    {
        panic!("{tag} 第 {i} 像素不同 {a:?} != {b:?}");
    }
    assert_eq!(got.len(), expected.len());
}

#[test]
fn compare_sampling_clips_alpha_and_playheads() {
    let mut frames = 0;
    for alpha in [true, false] {
        for [w, h] in [[1, 1], [1, 37], [81, 1], [7, 11], [63, 51], [111, 103]] {
            let image = pattern(w, h, alpha);
            for dpi in [1., 1.25, 1.5, 2.] {
                for width in 1..=35 {
                    let height = 41;
                    let back: Vec<_> = (0..width * height)
                        .map(|i| [(i * 79) as u8, (i * 13) as u8, i as u8, (i * 47) as u8])
                        .collect();
                    for (i, (x, y, dx, dy)) in [
                        (0., 0., w as f32, h as f32), // 1:1
                        (-0.5, -0.5, 39.5, 51.),
                        (0.0019, 0.002, 76., 67.), // 权重可被舍入为 256
                        (-62.2, -12.6, 113.1, 95.),
                        (2.3, 3.7, 21.7, 5.2),
                        (0., -12., 34., 13000.),
                        (41., 42., 1., 1.),
                    ]
                    .into_iter()
                    .enumerate()
                    {
                        let target = Rect::from_min_size(pos2(x, y), vec2(dx, dy));
                        let clip = if i % 2 == 1 {
                            Rect::from_min_max(pos2(2.7, 1.3), pos2(22.5, 25.9))
                        } else {
                            Rect::EVERYTHING
                        };
                        let blit = Blit {
                            image: image.clone(),
                            target,
                            clip,
                            playhead: if i % 3 == 0 { None } else { Some(0.696) },
                        };
                        let mut expected = back.clone();
                        blit.reference(&mut expected, width, dpi);
                        let mut scalar = back.clone();
                        blit.draw(&mut scalar, width, dpi, false);
                        equal(&scalar, &expected, "scalar");
                        let mut actual = back.clone();
                        blit.composite(&mut actual, width, dpi);
                        equal(&actual, &expected, "auto");
                        // 特意逆序遍历大小为七行的条带，让取样行重用跨越奇数边界，
                        // 同时验证裁剪外、末尾不足整带以及播放线覆盖。
                        let mut bands = back.clone();
                        if let Some(paint) = blit.prepare(width, height, dpi, true) {
                            for (i, band) in bands.chunks_mut(7 * width).enumerate().rev() {
                                paint(i * 7, band);
                            }
                        }
                        equal(&bands, &expected, "bands");
                        frames += 1;
                    }
                }
            }
        }
    }
    println!("blit_exact_frames={frames} paths=scalar,auto,bands max_channel_error=0");
}

#[test]
fn all_vertical_weights_match_with_odd_tail() {
    let mut a = [[0; 4]; 35];
    let mut b = a;
    for i in 0..a.len() {
        for c in 0..4 {
            a[i][c] = ((i * 6449 + c * 12817) % 65281) as u16;
            b[i][c] = 65280 - a[i][c];
        }
    }
    // 首个完整块不透明，其余块含透明像素和会触发饱和加法的颜色。
    for p in &mut a[..8] {
        p[3] = 65280;
    }
    for p in &mut b[..8] {
        p[3] = 65280;
    }
    for fy in 0..=256 {
        let mut expected = [[230, 77, 201, 111]; 35];
        let mut got = expected;
        vertical(&mut expected, &a, &b, fy, false);
        vertical(&mut got, &a, &b, fy, true);
        equal(&got, &expected, "vertical");
    }
}

/// 同一进程交替计时，避免按时间驱动的窗口测试采样到不同的相机路径。
/// 只统计合成调用本身，像素对照、背景初始化和分位数统计位于计时区间外。
#[cfg(feature = "metrics")]
#[test]
fn fixed_composite_trace() {
    use std::time::Instant;
    #[cfg(target_arch = "x86_64")]
    println!(
        "runtime_avx2={}",
        std::arch::is_x86_feature_detected!("avx2")
    );
    let (width, height) = (2160, 1350);
    let mut old = vec![[0; 4]; width * height];
    let mut new = old.clone();
    let cases = [
        ("mask", 1120, 700, false),
        ("alpha", 256, 128, true),
        ("photo", 1440, 900, false),
        ("downscale", 3840, 2160, true),
    ];
    for (name, w, h, alpha) in cases {
        let image = pattern(w, h, alpha);
        let clip = Rect::from_min_max(
            if name == "mask" {
                pos2(246., 54.)
            } else {
                pos2(8., 44.)
            },
            pos2(1430., 860.),
        );
        let mut times = [Vec::new(), Vec::new()];
        for i in 0..50 {
            let t = i as f32 * 0.243;
            let scale = if name == "downscale" {
                0.33 + 0.04 * t.cos()
            } else {
                (clip.width() / w as f32).min(clip.height() / h as f32)
                    * (1. + 0.7 * (1. - (3. * t).cos()))
            };
            let target = Rect::from_center_size(
                clip.center() + vec2(90. * t.sin(), 50. * (t * 2.).sin()),
                vec2(w as f32, h as f32) * scale,
            );
            let blit = Blit {
                image: image.clone(),
                target,
                clip,
                playhead: None,
            };
            old.fill([39, 48, 56, 255]);
            new.copy_from_slice(&old);
            for j in [i % 2, 1 - i % 2] {
                let start = Instant::now();
                if j == 0 {
                    blit.reference(&mut old, width, 1.5);
                } else {
                    blit.composite(&mut new, width, 1.5);
                }
                if i >= 2 {
                    times[j].push(start.elapsed().as_secs_f64() * 1000.);
                }
            }
            equal(&new, &old, name);
        }
        for t in &mut times {
            t.sort_by(f64::total_cmp);
        }
        let [a, b] = times;
        println!(
            "blit_trace={name} measured=48 exact=50 before_ms={:.3}/{:.3} after_ms={:.3}/{:.3} speedup={:.2}x (p50/p95)",
            a[23],
            a[45],
            b[23],
            b[45],
            a[23] / b[23]
        );
    }
}

#[test]
fn softbuffer_conversion_zeroes_high_byte_and_preserves_tail() {
    let src: Vec<_> = (0..101).map(|i| (i * 42191803u32).to_le_bytes()).collect();
    for len in 1..=src.len() {
        let mut dest = vec![u32::MAX; len + 2];
        let rgba = bytemuck::cast_slice_mut(&mut dest[1..=len]);
        rgba.copy_from_slice(&src[..len]);
        window(rgba);
        assert_eq!((dest[0], dest[len + 1]), (u32::MAX, u32::MAX));
        for (out, [r, g, b, _]) in dest[1..=len].iter().zip(&src) {
            assert_eq!(*out, u32::from_be_bytes([0, *r, *g, *b]));
        }
    }
}

/// 遮罩使用 make_mut 修改同一个字段。即使像素内容碰巧相同也必须失效，
/// 关闭查看器时不能让上帧缓存保留解码后的大图。
#[test]
fn overlay_stamp_lifetime_and_changes() {
    let mut b = Blit {
        image: pattern(16, 8, true),
        target: Rect::from_min_size(pos2(0., 1.), vec2(48., 24.)),
        clip: Rect::EVERYTHING,
        playhead: None,
    };
    let stamp = b.stamp();
    assert!(stamp.matches(&b));
    assert_eq!(Arc::strong_count(&b.image), 1);
    b.playhead = Some(0.3);
    assert!(!stamp.matches(&b));
    b.playhead = None;
    b.clip = b.target;
    assert!(!stamp.matches(&b));
    b.clip = Rect::EVERYTHING;
    b.target.min.x += 0.25;
    assert!(!stamp.matches(&b));
    b.target.min.x -= 0.25;
    assert!(stamp.matches(&b));
    Arc::make_mut(&mut b.image).pixels_mut()[0] = Color32::RED;
    assert!(stamp.image.upgrade().is_none() && !stamp.matches(&b));
    let current = b.stamp();
    drop(b);
    assert!(current.image.upgrade().is_none());
}

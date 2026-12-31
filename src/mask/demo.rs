//! 可复现的遮罩测试图：用多层山脊与天体构造可辨别的轮廓，检查
//! 半透明边缘、暗部 RGB 和黑白模式，离线运行不读取用户文件。
use image::{Rgba, RgbaImage};

fn mix(a: [f32; 3], b: [f32; 3], t: f32) -> [f32; 3] {
    std::array::from_fn(|i| a[i] + (b[i] - a[i]) * t.clamp(0., 1.))
}
fn noise(x: u32, y: u32) -> f32 {
    let mut h = x.wrapping_mul(0x31415927) ^ y.wrapping_mul(0xa937bc91);
    h = (h ^ (h >> 14)).wrapping_mul(0x98265879);
    (h ^ (h >> 13)) as f32 / u32::MAX as f32
}
fn ridge(x: f32, layer: u32) -> f32 {
    let f = layer as f32;
    let mut level =
        300. + 75. * f + 45. * (x * 0.009 + 2.5 * f).sin() + 52. * (x * 0.004 + f).sin();
    for i in 0..8 {
        let scale = 240. / (1 << i) as f32;
        let t = x / scale;
        let a = t as u32;
        let seed = layer * 11 + i;
        level += (noise(a, seed) * (1. - t.fract()) + noise(a + 1, seed) * t.fract() - 0.5)
            * scale
            * 0.87;
    }
    level
}
pub fn sample() -> RgbaImage {
    let heights: Vec<[f32; 5]> = (0..1120)
        .map(|x| std::array::from_fn(|j| ridge(x as f32, j as u32)))
        .collect();
    let layers = [
        [130., 110., 152.],
        [81., 84., 139.],
        [49., 65., 113.],
        [26., 46., 85.],
        [12., 27., 54.],
    ];
    RgbaImage::from_fn(1120, 700, |x, y| {
        let xf = x as f32;
        let yf = y as f32;
        let n = noise(x, y);
        let d = (xf - 686.).hypot(yf - 204.);
        let mut rgb = mix([16., 25., 66.], [112., 109., 185.], yf / 255.);
        rgb = mix(rgb, [255., 173., 141.], (yf - 150.) / 207.);
        rgb = mix(rgb, [255., 198., 148.], 0.68 * (-d / 154.).exp());
        if n > 0.998 && y < 185 {
            rgb = mix(rgb, [245., 240., 218.], 0.82);
        }
        rgb = mix(rgb, [255., 236., 194.], 73. - d);
        for (h, col) in heights[x as usize].iter().zip(layers) {
            if yf > *h {
                rgb = mix(col, [154., 172., 206.], 0.31 * (yf - h) / 130.);
            }
        }
        let [r, g, b] = rgb.map(|v| (v + 4. * (n - 0.5)).clamp(0., 255.) as u8);
        Rgba([r, g, b, 255])
    })
}

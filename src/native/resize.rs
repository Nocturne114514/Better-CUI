//! 仅在内置回放中请求改变自己的客户区。窗口管理器可能异步应用请求，
//! 以实际完成 present 的尺寸为准，避免把一次 API 调用当作成功换帧。
use super::*;
use winit::dpi::PhysicalSize;

const SIZES: [(f32, u32, u32); 4] = [
    (1.5, 1211, 803),
    (4., 1356, 787),
    (6.5, 1168, 822),
    (9., 1440, 900),
];

#[derive(Default)]
pub(super) struct Probe {
    verified: usize,
    pending: Option<PhysicalSize<u32>>,
    last: Option<PhysicalSize<u32>>,
}

impl Probe {
    /// 同一客户区每帧可以只更新部分行。换尺寸后首帧必须覆盖所有行，
    /// 即使操作系统复用了内存，前一帧的行跨度也不再可信。
    pub(super) fn presented(
        &mut self,
        window: &Window,
        size: PhysicalSize<u32>,
        rows: usize,
        seconds: f32,
    ) -> Result<()> {
        if self.last.replace(size) != Some(size) {
            anyhow::ensure!(
                rows == size.height as usize,
                "调整窗口后首帧未覆盖完整客户区"
            );
            println!(
                "resize_present={}x{} dpi={} refreshed={rows}",
                size.width,
                size.height,
                window.scale_factor()
            );
        }
        if let Some(expected) = self.pending {
            if size == expected {
                self.verified += 1;
                self.pending = None;
            }
        } else if let Some(&(at, w, h)) = SIZES.get(self.verified)
            && seconds >= at
        {
            let next = LogicalSize::new(w, h).to_physical::<u32>(window.scale_factor());
            anyhow::ensure!(next != size, "客户区已提前改变，回放无效");
            self.pending = Some(next);
            let _ = window.request_inner_size(next);
        }
        Ok(())
    }

    pub(super) fn verify(&self) -> Result<()> {
        anyhow::ensure!(
            self.verified == SIZES.len(),
            "只验证了 {} 次窗口变化，待确认尺寸 {:?}",
            self.verified,
            self.pending
        );
        println!("resize_verified={} submitted=0", self.verified);
        Ok(())
    }
}

/// 在两个完整的 CPU 窗口中同时回放。一次只改变尺寸或 DPI，
/// 中途换行跨度，并使两次密度切换前后的物理尺寸完全相同。
#[test]
fn dpi_resize_preserved_matches_full() -> Result<()> {
    let mut full = Cpu::new();
    let mut cached = Cpu::new();
    let mut a = App::resize_example()?;
    let mut b = App::resize_example()?;
    let mut lhs = vec![];
    let mut rhs = vec![];
    let mut frame = 0;
    let mut partial = 0;
    for ([w, h], dpi) in [
        ([1440, 900], 1.),
        ([1440, 900], 1.25),
        ([1661, 1099], 1.25),
        ([1661, 1099], 1.5),
        ([2133, 1447], 2.),
        ([2133, 1447], 1.5),
        ([1603, 999], 1.5),
        ([1603, 999], 1.),
    ] {
        lhs.resize(w * h, 0);
        rhs.resize(w * h, 0);
        // 四帧预热，随后每八帧一组独立手势。换密度时上一组已抬指。
        for step in 0..if frame == 0 { 12 } else { 8 } {
            lhs.fill(0xdeadbeef);
            for (cpu, app, keep, buffer) in [
                (&mut full, &mut a, false, &mut lhs),
                (&mut cached, &mut b, true, &mut rhs),
            ] {
                let mut raw = RawInput {
                    screen_rect: Some(Rect::from_min_size(
                        Pos2::ZERO,
                        vec2(w as f32, h as f32) / dpi,
                    )),
                    time: Some(frame as f64 / 60.),
                    ..Default::default()
                };
                raw.viewports
                    .get_mut(&egui::ViewportId::ROOT)
                    .unwrap()
                    .native_pixels_per_point = Some(dpi);
                app.relink_input(&mut raw)?;
                cpu.preserved = keep && frame > 0;
                let out = cpu.frame(app, raw, [w, h], Some(buffer), None);
                assert_eq!(out.pixels_per_point, dpi);
            }
            assert!(lhs == rhs, "保留像素不符，帧 {frame}，{w}×{h}，DPI {dpi}");
            if step == 0 {
                assert_eq!(cached.refreshed, h);
            }
            partial += usize::from(cached.refreshed < h);
            frame += 1;
        }
    }
    a.verify_relink_probe()?;
    b.verify_relink_probe()?;
    assert!(partial > 0);
    println!("resize_exact={frame} partial={partial} full_on_change=7");
    Ok(())
}

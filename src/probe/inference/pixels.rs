//! 只在显式推理测量中使用。对照解码事件和交给 softbuffer 的最终 RGB，
//! 独立于窗口纹理缓存、脏行判断和并行绘制。普通窗口不拷贝采样图片。
use anyhow::{Result, ensure};
use egui::{
    ClippedPrimitive, Color32, ColorImage, Pos2, Rect, TextureId, TextureOptions, TexturesDelta,
    epaint::{ImageDelta, Mesh, Primitive},
};
use raster_reference as old;

#[derive(Default)]
pub(super) struct Check {
    // 最多保留一张尚未呈现的图。后端一次送来多张时只检查本帧实际可见的那一张。
    source: Option<ColorImage>,
    area: Option<(Rect, Rect)>,
    pending: Option<Result<(usize, usize)>>,
    pub(super) badge: Option<Rect>,
    pub(super) excluded: usize,
    pub(super) frames: usize,
    pub(super) pixels: usize,
}

impl Check {
    pub(super) fn received(&mut self, image: &ColorImage) {
        self.source = Some(image.clone());
        self.area = None;
    }

    pub(super) fn visible(&mut self, area: Option<(Rect, Rect)>) {
        // 旧矩形不能沿用。父节点在首张成图到达时会重新划分网格。
        self.area = area;
    }

    pub(super) fn inspect(&mut self, dpi: f32, width: usize, buffer: &[[u8; 4]]) {
        let Some((target, clip)) = self.area.take() else {
            return;
        };
        if let Some(image) = self.source.take() {
            self.pending = Some(compare(image, target, clip, dpi, width, buffer, self.badge));
        }
    }

    /// 只有 present 成功且显存查询成功，才把此次比较计入结果。
    pub(super) fn presented(&mut self) -> Result<()> {
        if let Some(stats) = self.pending.take() {
            let (count, excluded) = stats?;
            self.excluded += excluded;
            self.frames += 1;
            self.pixels += count;
        }
        Ok(())
    }
}

/// 用独立发布的串行光栅器只画这一张图。重新创建纹理和完整 UV，不复制待测网格，
/// 避免错误的纹理增量或 UV 同时污染两边。保留物理原点，平移到局部缓冲区会改变
/// 三角形边界与重心坐标的浮点舍入，高对比度图像会因此出现人工色差。
fn reference(
    image: ColorImage,
    target: Rect,
    clip: Rect,
    dpi: f32,
    width: usize,
    height: usize,
) -> Vec<[u8; 4]> {
    let id = TextureId::Managed(1);
    let mut mesh = Mesh::with_texture(id);
    mesh.add_rect_with_uv(
        target,
        Rect::from_min_max(Pos2::ZERO, egui::pos2(1., 1.)),
        Color32::WHITE,
    );
    let job = ClippedPrimitive {
        clip_rect: clip,
        primitive: Primitive::Mesh(mesh),
    };
    let mut textures = TexturesDelta::default();
    textures
        .set
        .entry(id)
        .or_default()
        .push(ImageDelta::full(image, TextureOptions::LINEAR));
    let mut rgba = vec![[0; 4]; width * height];
    old::EguiSoftwareRender::new(old::ColorFieldOrder::Rgba)
        .with_caching(false)
        .render(
            &mut old::BufferMutRef::new(&mut rgba, width, height),
            &[job],
            &textures,
            dpi,
        );
    rgba
}

fn compare(
    image: ColorImage,
    target: Rect,
    clip: Rect,
    dpi: f32,
    width: usize,
    buffer: &[[u8; 4]],
    badge: Option<Rect>,
) -> Result<(usize, usize)> {
    let [w, h] = image.resolution();
    ensure!(
        width > 0
            && buffer.len().is_multiple_of(width)
            && w > 0
            && h > 0
            && dpi.is_finite()
            && dpi > 0.,
        "无效的预览或窗口尺寸"
    );
    let area = (target * dpi).intersect(clip * dpi);
    ensure!(
        target.is_finite() && target.is_positive() && area.is_positive(),
        "预览网格不可见"
    );
    // 留出一圈物理像素避开边缘的抗锯齿。只比较裁剪后完整落入窗口的像素，
    // 不允许用端口图标大小的残片或空矩形通过检查。
    let x0 = (area.left().ceil() as usize).saturating_add(1);
    let y0 = (area.top().ceil() as usize).saturating_add(1);
    let x1 = width.min(area.right().floor() as usize).saturating_sub(1);
    let y1 = (buffer.len() / width)
        .min(area.bottom().floor() as usize)
        .saturating_sub(1);
    ensure!(
        x1.saturating_sub(x0) >= 16 && y1.saturating_sub(y0) >= 16,
        "可见预览区域不足 16×16"
    );
    let expected = reference(image, target, clip, dpi, width, buffer.len() / width);
    // 标签背景和文字会覆盖原图。只扣除实际标签及一圈物理抗锯齿像素，
    // 单独报告扣除量，并确保不能用大面积遮挡掩盖整幅图的缺失。
    let badge = badge.map(|b| (b * dpi).expand(1.));
    let mut excluded = 0;
    for y in y0..y1 {
        for x in x0..x1 {
            if badge.is_some_and(|b| b.contains(egui::pos2(x as f32 + 0.5, y as f32 + 0.5))) {
                excluded += 1;
                continue;
            }
            let i = y * width + x;
            let [_, r, g, b] = u32::from_ne_bytes(buffer[i]).to_be_bytes();
            let [red, green, blue, alpha] = expected[i];
            ensure!(
                alpha == 255 && [r, g, b] == [red, green, blue],
                "窗口预览像素不符 ({x},{y}) 期望 {:?} 实际 {:?} 区域 {area:?} 源 {w}×{h}",
                expected[i],
                [r, g, b]
            );
        }
    }
    let total = (x1 - x0) * (y1 - y0);
    ensure!(
        total - excluded >= 256 && excluded <= total / 4,
        "来源标签遮挡过多"
    );
    Ok((total - excluded, excluded))
}

#[cfg(test)]
mod tests {
    use super::*;
    use egui::{Color32, Pos2, vec2};

    #[test]
    fn inference_pixels_interpolation_and_stale_frame() -> Result<()> {
        // 2×2 的四角渐变，在 2× DPI 下变成 32×32。闭式计算颜色，
        // 不复用实际采样函数生成期望值。裁剪外刻意使用错误颜色。
        let source = ColorImage::new(
            [2, 2],
            vec![
                Color32::BLACK,
                Color32::RED,
                Color32::GREEN,
                Color32::YELLOW,
            ],
        );
        let rect = Rect::from_min_size(Pos2::ZERO, vec2(16., 16.));
        let clip = rect.shrink(2.);
        let mut buffer = vec![[0; 4]; 32 * 32];
        for y in 4..28 {
            for x in 4..28 {
                let channel =
                    |i: usize| ((i as f64 - 7.5) / 16. * 255.).clamp(0., 255.).round() as u8;
                buffer[y * 32 + x] =
                    u32::from_be_bytes([0, channel(x), channel(y), 0]).to_ne_bytes();
            }
        }
        let mut check = Check::default();
        check.received(&source);
        check.visible(Some((rect, clip)));
        check.inspect(2., 32, &buffer);
        assert_eq!(check.frames, 0);
        check.presented()?;
        assert_eq!((check.frames, check.pixels), (1, 484));
        // 模拟相同纹理 ID 的一张新图只刷新了部分行。
        buffer[15 * 32 + 12] = [0; 4];
        assert!(compare(source.clone(), rect, clip, 2., 32, &buffer, None).is_err());
        assert!(compare(source.clone(), rect, rect.shrink(6.), 2., 32, &buffer, None).is_err());
        let small = Rect::from_center_size(egui::pos2(6.25, 7.75), vec2(1., 1.));
        let (checked, excluded) =
            compare(source.clone(), rect, clip, 2., 32, &buffer, Some(small))?;
        assert!(excluded > 0 && checked + excluded == 484);
        assert!(compare(source, rect, clip, 2., 32, &buffer, Some(clip)).is_err());
        Ok(())
    }
}

use constify::constify;

use crate::{
    BufferMutRef,
    color::{SelectedImpl, vec4_to_u8x4},
    egui_texture::EguiTexture,
    raster::{
        bary::SingleStepper,
        span::{calc_row_span, step_rcp},
    },
    render::DrawInfo,
};

#[constify]
pub fn draw_tri<const SUBPIX_BITS: i32>(
    simd_impl: impl SelectedImpl,
    buffer: &mut BufferMutRef,
    texture: &EguiTexture,
    draw: &DrawInfo,
    #[constify] vert_col_vary: bool,
    #[constify] vert_uvs_vary: bool,
    #[constify] alpha_blend: bool,
) {
    simd_impl.dispatch(|simd_impl| {
        draw_tri_impl::<SUBPIX_BITS, vert_col_vary, vert_uvs_vary, alpha_blend>(
            simd_impl, buffer, texture, draw,
        )
    })
}

#[inline]
#[allow(non_upper_case_globals)]
fn draw_tri_impl<
    const SUBPIX_BITS: i32,
    const vert_col_vary: bool,
    const vert_uvs_vary: bool,
    const alpha_blend: bool,
>(
    simd_impl: impl SelectedImpl,
    buffer: &mut BufferMutRef,
    texture: &EguiTexture,
    draw: &DrawInfo,
) {
    let Some((ss_min, ss_max, sp_inv_area, mut stepper)) =
        SingleStepper::from_ss_tri_backface_cull::<SUBPIX_BITS>(draw.clip_bounds, &draw.ss_tri)
    else {
        return;
    };

    let step_rcp = step_rcp(&stepper);

    let mut vert_col_stepper = if vert_col_vary {
        stepper.attr(&draw.colors, sp_inv_area)
    } else {
        Default::default()
    };

    let mut vert_uv_stepper = if vert_uvs_vary {
        stepper.attr(&draw.uv, sp_inv_area)
    } else {
        Default::default()
    };

    // 窗口的上下阴影与水平边缘在 Y 方向渐变，同一行可能只有一种颜色。
    // 检查重心插值实际算出的步长，不能仅凭顶点同色或接近水平就跳过
    // 逐像素浮点累加。条带之间仍按原顺序推进 Y，避免改变边缘舍入。
    let flat_row =
        vert_col_vary && !vert_uvs_vary && vert_col_stepper.step_x == crate::math::vec4::Vec4::ZERO;
    // 只对白色无调色的水平图像行省去通用 UV 分支。文字着色、旋转、
    // 环绕与最近邻仍由下方通用路径处理，不改变它们的坐标及混合语义。
    let image_row = vert_uvs_vary
        && !vert_col_vary
        && alpha_blend
        && draw.const_vert_color_u8x4 == [255; 4]
        && vert_uv_stepper.step_x.y == 0.
        && texture.options.wrap_mode == egui::TextureWrapMode::ClampToEdge
        && texture.options.magnification == egui::TextureFilter::Linear;
    let max_cols = ss_max.x - ss_min.x;

    // 必须从未经条带裁剪的顶点算出浮点步长。直接移动顶点或按带重新算重心
    // 会改变亚像素舍入。跨带时整数边函数可跳步，浮点属性仍按原顺序累加。
    let first = ss_min.y.max(buffer.first_row as i64);
    if first >= ss_max.y {
        return;
    }
    let skipped = first - ss_min.y;
    if skipped > 0 {
        for edge in &mut stepper.step {
            edge.row += edge.step.y * skipped;
        }
        for _ in 0..skipped {
            if vert_col_vary {
                vert_col_stepper.row_step();
            }
            if vert_uvs_vary {
                vert_uv_stepper.row_step();
            }
        }
    }
    for ss_y in first..ss_max.y {
        let y = ss_y as usize - buffer.first_row;
        stepper.row_start();
        if vert_col_vary {
            vert_col_stepper.row_start();
        }
        if vert_uvs_vary {
            vert_uv_stepper.row_start();
        }

        if let Some((start, end)) = calc_row_span(&stepper, max_cols, &step_rcp) {
            if vert_col_vary {
                vert_col_stepper.attr += vert_col_stepper.step_x * start as f32;
            }
            if vert_uvs_vary {
                vert_uv_stepper.attr += vert_uv_stepper.step_x * start as f32;
            }
            let ss_start = (ss_min.x + start) as usize;
            let ss_end = (ss_min.x + end) as usize;

            if !alpha_blend && !vert_col_vary && !vert_uvs_vary {
                // 节点大面积的纯色填充，可连续写入且不用读取旧像素。
                buffer
                    .get_mut_span(ss_start, ss_end, y)
                    .fill(draw.const_tri_color_u8x4);
            } else if image_row && ss_end - ss_start >= 16 {
                super::image_row::draw(
                    texture,
                    buffer.get_mut_span(ss_start, ss_end, y),
                    vert_uv_stepper.attr,
                    vert_uv_stepper.step_x.x,
                );
            } else if flat_row {
                // 先把顶点色量化到 8 位，再按原来的整数规则乘纹理色。直接用
                // 浮点乘积量化一次会使半透明纹理在暗色背景上有一档色差。
                let color = simd_impl.unorm_mult4x4(
                    vec4_to_u8x4(&vert_col_stepper.attr),
                    draw.const_tex_color_u8x4,
                );
                let dst = buffer.get_mut_span(ss_start, ss_end, y);
                if alpha_blend {
                    simd_impl.egui_blend_u8_slice_one_src(color, dst);
                } else {
                    dst.fill(color);
                }
            } else if alpha_blend && !vert_uvs_vary {
                let dst = buffer.get_mut_span(ss_start, ss_end, y);
                if vert_col_vary {
                    simd_impl.egui_blend_u8_slice_one_src_tinted_fn(
                        draw.const_tex_color_u8x4,
                        || {
                            let v = vec4_to_u8x4(&vert_col_stepper.attr);
                            vert_col_stepper.col_step();
                            v
                        },
                        dst,
                    )
                } else {
                    simd_impl.egui_blend_u8_slice_one_src(draw.const_tri_color_u8x4, dst)
                }
            } else {
                for ss_x in ss_start..ss_end {
                    let src = if vert_uvs_vary || vert_col_vary {
                        let tex_color = if vert_uvs_vary {
                            texture.sample_bilinear(vert_uv_stepper.attr)
                        } else {
                            draw.const_tex_color_u8x4
                        };
                        let vert_color = if vert_col_vary {
                            vec4_to_u8x4(&vert_col_stepper.attr)
                        } else {
                            draw.const_vert_color_u8x4
                        };
                        crate::color::GenericImpl.unorm_mult4x4(vert_color, tex_color)
                        //^ `simd_impl.unorm_mult4x4` is slower at least in avx2 and sse4.1
                    } else {
                        draw.const_tri_color_u8x4
                    };
                    let pixel = buffer.get_mut(ss_x, y);
                    *pixel = if alpha_blend {
                        simd_impl.egui_blend_u8(src, *pixel)
                    } else {
                        src
                    };
                    if vert_col_vary {
                        vert_col_stepper.col_step();
                    }
                    if vert_uvs_vary {
                        vert_uv_stepper.col_step();
                    }
                }
            }
        };

        stepper.row_step();
        if vert_col_vary {
            vert_col_stepper.row_step();
        }
        if vert_uvs_vary {
            vert_uv_stepper.row_step();
        }
    }
}

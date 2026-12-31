//! 隔离 SDXL 原图回传。只接受已经启动的内置双层推理测量，逐帧推进同一原生窗口。
//! 第一轮的采样与设备记录先验收，再单独运行 LoadImage → PreviewImage，防止把
//! 留在画布上的旧贴图、首轮输出或重复执行扩散模型误报为复用成功。
use super::*;
use crate::gallery::{Destination, Still, history::History};
use image::RgbImage;

const OUTPUT: &str = "11:5";

pub(super) enum Replay {
    Generating,
    Viewing {
        // 两次窗口提交分别来自实时事件和按任务 ID 重新下载的原件。
        history: bool,
        still: Still,
        expected: RgbImage,
        checked: Option<Result<usize>>,
    },
    Uploading {
        expected: RgbImage,
        nodes: usize,
    },
    Reloading {
        expected: RgbImage,
        loader: String,
        output: String,
    },
    Done,
}

impl Replay {
    pub(super) fn generating(&self) -> bool {
        matches!(self, Self::Generating)
    }
    pub(super) fn done(&self) -> bool {
        matches!(self, Self::Done)
    }
}

/// 校验完全落在裁剪区域内的物理像素。小屏可以只显示中间部分，但不允许
/// 只比较极少数像素或把被缩小的缩略图当作原图。窗口格式为原生端序 0x00RRGGBB。
fn compare_buffer(
    expected: &RgbImage,
    target: egui::Rect,
    clip: egui::Rect,
    dpi: f32,
    width: usize,
    pixels: &[[u8; 4]],
) -> Result<usize> {
    let origin = target.min.to_vec2() * dpi;
    let size = vec2(expected.width() as f32, expected.height() as f32);
    ensure!(
        (origin - origin.round()).length() < 0.01 && (target.size() * dpi - size).length() < 0.01,
        "查看器未按 1:1 对齐物理像素"
    );
    let left = origin.x.round() as i32;
    let top = origin.y.round() as i32;
    let x0 = left.max(0).max((clip.left() * dpi).ceil() as i32);
    let y0 = top.max(0).max((clip.top() * dpi).ceil() as i32);
    let x1 = (left + expected.width() as i32)
        .min(width as i32)
        .min((clip.right() * dpi).floor() as i32);
    let y1 = (top + expected.height() as i32)
        .min((pixels.len() / width) as i32)
        .min((clip.bottom() * dpi).floor() as i32);
    ensure!(x0 < x1 && y0 < y1, "原图不可见");
    let count = ((x1 - x0) * (y1 - y0)) as usize;
    ensure!(count * 4 >= expected.len() / 3, "可见原图不足四分之一");
    for y in y0..y1 {
        for x in x0..x1 {
            let [r, g, b] = expected.get_pixel((x - left) as u32, (y - top) as u32).0;
            let actual = u32::from_ne_bytes(pixels[y as usize * width + x as usize]);
            ensure!(
                actual == u32::from_be_bytes([0, r, g, b]),
                "原图与窗口像素不符 ({x}, {y})"
            );
        }
    }
    Ok(count)
}

impl App {
    pub(crate) fn begin_reuse_probe(&mut self) -> Result<()> {
        ensure!(
            self.inference.is_some()
                && self.base == crate::probe::inference::SERVER
                && self.serial == 0,
            "原图回传仅限内置隔离推理"
        );
        self.reuse_probe = Some(Replay::Generating);
        Ok(())
    }

    pub(crate) fn check_reuse_buffer(
        &mut self,
        blit: Option<&crate::blit::Blit>,
        dpi: f32,
        width: usize,
        pixels: &[[u8; 4]],
    ) {
        if let Some(Replay::Viewing {
            expected, checked, ..
        }) = &mut self.reuse_probe
        {
            *checked = Some(
                blit.context("缺少查看器原图")
                    .and_then(|b| compare_buffer(expected, b.target, b.clip, dpi, width, pixels)),
            );
        }
    }

    /// 在上次 present 和 DXGI 采样均成功后进入下一步。任何错误均返回给原生窗口，
    /// 立即终止诊断，不重试上传或排队。常规窗口没有回放状态。
    pub(crate) fn step_reuse_probe(&mut self, ctx: &egui::Context) -> Result<()> {
        if self.reuse_probe.is_none() || self.working() {
            return Ok(());
        }
        let Some(phase) = self.reuse_probe.take() else {
            return Ok(());
        };
        let next = match phase {
            Replay::Generating => {
                let run = self.inference.as_ref().context("推理测量已结束")?;
                if self.serial == 0 || run.pending_frame() {
                    Replay::Generating
                } else {
                    run.verify(&self.gallery, &self.status)?;
                    let still = self
                        .gallery
                        .nodes
                        .get(OUTPUT)
                        .and_then(|v| v.first())
                        .and_then(|f| f.still())
                        .context("未收到嵌套成图")?;
                    let expected =
                        image::load_from_memory(&std::fs::read(&still.source.path)?)?.to_rgb8();
                    ensure!(expected.dimensions() == (1024, 1024), "原图尺寸不符");
                    self.gallery.open(OUTPUT, 0);
                    self.gallery.prepare_pixels()?;
                    Replay::Viewing {
                        history: false,
                        still,
                        expected,
                        checked: None,
                    }
                }
            }
            Replay::Viewing {
                history,
                still,
                expected,
                checked,
            } => {
                let count = checked.context("查看器没有提交")??;
                if history {
                    println!("history_buffer_pixels={count} rgb_mismatches=0 original_bytes=match");
                    let nodes = list(&self.g()["nodes"]).len();
                    self.start_preview_input(still, Destination::New)?;
                    // 与查看器菜单上传相同，后台工作线程接管原件后就可以释放历史图库。
                    self.jobs.viewer = None;
                    Replay::Uploading { expected, nodes }
                } else {
                    println!("viewer_buffer_pixels={count} rgb_mismatches=0");
                    let id = self
                        .inference
                        .as_ref()
                        .and_then(|r| r.first_job.as_deref())
                        .context("缺少首轮任务编号")?;
                    // 专用测量窗口同步等待读取，正常面板仍使用异步请求。确保下载与实时
                    // 事件落在两个临时文件里，并核对整份 PNG，连同嵌入的工作流一起检查。
                    self.gallery.close();
                    let mut viewer = History::from_job(ctx, &self.base, id, false)?;
                    viewer.verify()?;
                    let downloaded = viewer
                        .gallery
                        .nodes
                        .get(id)
                        .filter(|batch| batch.len() == 1)
                        .and_then(|batch| batch[0].still())
                        .context("历史记录应只含一张成图")?;
                    ensure!(
                        still.source.path.as_os_str() != downloaded.source.path.as_os_str()
                            && std::fs::read(&still.source.path)?
                                == std::fs::read(&downloaded.source.path)?,
                        "历史记录原件与首轮成图不一致"
                    );
                    viewer.gallery.prepare_pixels()?;
                    self.jobs.viewer = Some(Box::new(viewer));
                    Replay::Viewing {
                        history: true,
                        still: downloaded,
                        expected,
                        checked: None,
                    }
                }
            }
            Replay::Uploading { expected, nodes } => {
                ensure!(
                    list(&self.g()["nodes"]).len() == nodes + 1 && !self.gallery.opened,
                    "回传未添加节点 · {}",
                    self.status
                );
                let n = &self.g()["nodes"][nodes];
                ensure!(
                    n["type"] == "LoadImage" && !mask::filename(n).is_empty(),
                    "新输入节点异常"
                );
                let loader = key(&n["id"]);
                self.add_preview(nodes, 0)?;
                let output = key(&self.g()["nodes"][self.canvas.selected[0]]["id"]);
                let api = prompt::compile_outputs(
                    &self.doc,
                    &self.catalog,
                    std::slice::from_ref(&output),
                )?;
                check_branch(&api, &loader, &output)?;
                self.preview_probe = Some((output.clone(), 0));
                self.run_selected()?;
                ensure!(self.serial == 2, "预览分支未入队");
                Replay::Reloading {
                    expected,
                    loader,
                    output,
                }
            }
            Replay::Reloading {
                expected,
                loader,
                output,
            } => {
                ensure!(
                    self.last_output == 2,
                    "第二轮没有收到输出 · {}",
                    self.status
                );
                let result = self
                    .gallery
                    .nodes
                    .get(&output)
                    .and_then(|v| v.first())
                    .and_then(|f| f.original.as_ref())
                    .context("缺少回传分支结果")?;
                // 核对服务端实际输出 PNG 的 prompt，防止预检正确但执行时退回整图。
                check_branch(&read_png_prompt(&result.path)?, &loader, &output)?;
                let rgb = image::load_from_memory(&std::fs::read(&result.path)?)?.to_rgb8();
                ensure!(rgb == expected, "回传后的 RGB 图像不一致");
                println!(
                    "reuse_branch_nodes=2 submissions={} reload_rgb_exact={}",
                    self.serial,
                    rgb.len() / 3
                );
                Replay::Done
            }
            Replay::Done => Replay::Done,
        };
        self.reuse_probe = Some(next);
        Ok(())
    }
}

fn check_branch(api: &V, loader: &str, output: &str) -> Result<()> {
    ensure!(
        api.as_object().is_some_and(|m| m.len() == 2)
            && api[loader]["class_type"] == "LoadImage"
            && api[output]["class_type"] == "PreviewImage"
            && api[output]["inputs"]["images"] == json!([loader, 0]),
        "回传分支应仅含加载和预览"
    );
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn reuse_buffer_checks_origin_clip_and_rgb() {
        let image = RgbImage::from_fn(6, 4, |x, y| image::Rgb([x as u8, y as u8, 203]));
        let target = egui::Rect::from_min_size(egui::pos2(-1., 1.), vec2(3., 2.));
        let clip = egui::Rect::from_min_max(egui::pos2(0., 1.5), egui::pos2(2., 3.));
        let mut pixels = vec![[0; 4]; 5 * 6];
        for y in 3..6 {
            for x in 0..4 {
                pixels[y * 5 + x] =
                    u32::from_be_bytes([0, (x + 2) as u8, (y - 2) as u8, 203]).to_ne_bytes();
            }
        }
        assert_eq!(
            compare_buffer(&image, target, clip, 2., 5, &pixels).unwrap(),
            12
        );
        assert!(compare_buffer(&image, target, clip, 1.5, 5, &pixels).is_err());
        pixels[28] = [0; 4];
        assert!(compare_buffer(&image, target, clip, 2., 5, &pixels).is_err());
    }
    #[test]
    fn reuse_branch_rejects_extra_model_or_wrong_source() {
        let mut api = json!({"14":{"class_type":"LoadImage"},"15":{"class_type":"PreviewImage","inputs":{"images":["14",0]}}});
        assert!(check_branch(&api, "14", "15").is_ok());
        api["16"] = json!({"class_type":"KSampler"});
        assert!(check_branch(&api, "14", "15").is_err());
        api.as_object_mut().unwrap().remove("16");
        api["15"]["inputs"]["images"][1] = json!(1);
        assert!(check_branch(&api, "14", "15").is_err());
    }
}

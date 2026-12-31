//! 验证采样期间的实际窗口。只提交编译时内置的测试图，固定回环地址，
//! 仅 checkpoint 模式允许显式指定隔离服务目录里的单个权重文件名。
use crate::{app::App, backend::Event, gallery::Gallery, graph};
use anyhow::{Context, Result, ensure};
use egui::{ClippedPrimitive, TextureId, epaint::Primitive};
use serde_json::Value as V;

#[cfg(all(windows, feature = "metrics"))]
mod pixels;

pub const SERVER: &str = "http://127.0.0.1:18190";
pub const GRAPH: &str = include_str!("../../scripts/compat/inference.json");

#[derive(Default)]
pub struct Inference {
    #[cfg(all(windows, feature = "metrics"))]
    live_pixels: pixels::Check,
    #[cfg(all(windows, feature = "metrics"))]
    result_pixels: pixels::Check,
    cuda: bool,
    checkpoint: bool,
    megapixel: bool,
    exposed: bool,
    nested: bool,
    received: usize,
    tagged: usize,
    // 进度消息与预览分开计数。首步和末步都不展示估时。
    counted_steps: u8,
    estimates: usize,
    resolution: [usize; 2],
    progress: f32,
    bar_visible: bool,
    bar_frames: usize,
    // 两个数字分别记录提交到光栅器、窗口 present 成功的最新采样序号。
    drawn: usize,
    #[cfg(all(windows, feature = "metrics"))]
    last: usize,
    shown: usize,
    final_image: bool,
    presented_result: bool,
    during_run: usize,
    // 只记第一次入队的编号。回传分支有自己的任务，不能覆盖生成原件的来源。
    pub(crate) first_job: Option<String>,
    ended: bool,
    failed: bool,
}

/// 两套内置图使用相同的采样链。深层用例再把采样器封装一层，
/// 让实时预览与最终图片具有不同深度，种子和设备报告都留在根图。
pub(crate) fn pack_sample(doc: &V, deep: bool) -> Result<V> {
    use serde_json::json;
    let (mut packed, indices) = crate::subgraph::pack(doc, None, &[2, 3, 4], &Default::default())?;
    let host = &mut packed["nodes"][indices[0]];
    ensure!(
        host["id"] == if deep { 11 } else { 7 },
        "采样示例的实例编号已改变"
    );
    host["title"] = json!("子图 · 采样与解码");
    host["size"] = if deep {
        json!([420, 790])
    } else {
        json!([415, 650])
    };
    host["pos"] = if deep {
        json!([670, 0])
    } else {
        json!([375, 0])
    };
    if deep {
        let report = packed["nodes"]
            .as_array_mut()
            .unwrap()
            .iter_mut()
            .find(|n| n["id"] == 6)
            .context("缺少设备报告")?;
        report["pos"] = json!([1140, 465]);
        let sampler = graph::list(&graph::graph(&packed, Some(0))["nodes"])
            .iter()
            .position(|n| n["id"] == 3)
            .context("缺少内层采样器")?;
        (packed, _) = crate::subgraph::pack(&packed, Some(0), &[sampler], &Default::default())?;
        let host = &packed["nodes"][indices[0]];
        ensure!(
            crate::exposures::paths(host, graph::subgraphs(&packed), "11") == ["11:12:3", "11:5"],
            "嵌套预览未映射到正确来源"
        );
    }
    Ok(packed)
}

pub fn begin(device: &str) -> Result<App> {
    ensure!(
        matches!(
            device,
            "cpu"
                | "cuda"
                | "cuda-subgraph"
                | "cuda-nested"
                | "checkpoint"
                | "checkpoint-subgraph"
                | "checkpoint-1024"
        ),
        "请选择 cpu、cuda、cuda-subgraph、cuda-nested、checkpoint、checkpoint-subgraph 或 checkpoint-1024"
    );
    let checkpoint = device.starts_with("checkpoint");
    let megapixel = device == "checkpoint-1024";
    let mut doc = graph::parse(if checkpoint {
        include_str!("../../scripts/compat/checkpoint.json")
    } else {
        GRAPH
    })?;
    if checkpoint {
        let name =
            std::env::var("BETTER_CUI_TEST_CHECKPOINT").context("须显式选择隔离测试权重文件名")?;
        ensure!(
            !name.contains(['/', '\\', ':']) && name.ends_with(".safetensors"),
            "仅接受 safetensors 文件名"
        );
        let catalog = crate::backend::catalog(SERVER)?;
        ensure!(
            catalog["BCUI_TrackCheckpoint"]["python_module"]
                == "custom_nodes.better_checkpoint_fixture"
                && catalog[crate::rgseed::CLASS]["python_module"]
                    == "custom_nodes.better_rg_fixture"
                && graph::list(
                    &catalog["CheckpointLoaderSimple"]["input"]["required"]["ckpt_name"][0]
                )
                .iter()
                .any(|v| v == &name),
            "隔离目录或测试节点不符"
        );
        doc["nodes"][0]["widgets_values"][0] = V::String(name);
    }
    // 固定的正方形 SDXL 样本单独校验，避免误读另一轮 512×384 的结果。
    if megapixel {
        ensure!(
            doc["nodes"][1]["type"] == "EmptyLatentImage",
            "测试图缺少初始潜变量"
        );
        doc["nodes"][1]["widgets_values"] = serde_json::json!([1024, 1024, 1]);
    }
    let nested = megapixel || matches!(device, "cuda-nested" | "checkpoint-subgraph");
    let exposed = device == "cuda-subgraph" || nested;
    if exposed {
        if nested && !checkpoint {
            // 模拟删除过节点的工作流，留出 7..10 的编号间隙。两套图
            // 使用相同路径，也验证原版与 Rust 不会重用已删除节点的 ID。
            doc["last_node_id"] = V::from(10);
        }
        doc = pack_sample(&doc, nested)?;
        if nested {
            // 保留本轮独立打包的图供原版浏览器回读，只写入隔离测试目录。
            let path = std::path::Path::new(if megapixel {
                "target/checkpoint-1024-workflow.json"
            } else if checkpoint {
                "target/checkpoint-subgraph-workflow.json"
            } else {
                "target/tiny-cuda-nested-workflow.json"
            });
            ensure!(!path.exists(), "请先移走旧的嵌套诊断工作流");
            graph::save(&doc, path)?;
        }
    }
    let mut app = App::new(doc, None, SERVER.into());
    app.inference = Some(Inference {
        cuda: device != "cpu",
        exposed,
        nested,
        checkpoint,
        megapixel,
        ..Default::default()
    });
    Ok(app)
}

impl Inference {
    fn sampler(&self) -> &'static str {
        match (self.exposed, self.nested) {
            (true, true) => "11:12:3",
            (true, false) => "7:3",
            _ => "3",
        }
    }
    fn output(&self) -> &'static str {
        match (self.exposed, self.nested) {
            (true, true) => "11:5",
            (true, false) => "7:5",
            _ => "5",
        }
    }
    // 低显存模式下的首次加载可能超过 90 秒。最终帧到达后还要经历一次实际窗口提交。
    pub fn deadline(&self) -> f32 {
        // 慢盘冷启动实测超过 900 秒。仅延长独立诊断窗口，普通队列保持原有时限。
        if self.checkpoint { 2400. } else { 90. }
    }
    pub fn pending_frame(&self) -> bool {
        // 最后一步之后 VAE 仍可能失败，此时永远等不到成图，不必耗完整个冷启动时限。
        self.ended && !self.failed && self.received == 8 && !self.presented_result
    }
    /// 只计入已归属本次提交的消息。后端历史里可能仍有旧图，不能据此通过验收。
    pub fn observe(&mut self, event: &Event) {
        match event {
            Event::Queued(id) => {
                self.first_job.get_or_insert_with(|| id.clone());
            }
            Event::Finished(_) => self.ended = true,
            Event::Error(_) => {
                self.failed = true;
                self.ended = true;
            }
            Event::Progress(id, value, counts) if id == self.sampler() => {
                if let Some(step) = counts
                    && step.total == 8
                    && (1..=8).contains(&step.value)
                {
                    self.counted_steps |= 1 << (step.value - 1);
                    self.estimates += usize::from(step.remaining.is_some());
                }
                self.progress = self.progress.max(*value)
            }
            Event::Live(id, image, tagged) if id == self.sampler() => {
                // 后端按 --preview-size 放大 JPEG。不能把潜空间尺寸当作传输图片尺寸。
                #[cfg(all(windows, feature = "metrics"))]
                self.live_pixels.received(image);
                self.resolution = image.resolution();
                self.received += 1;
                self.tagged += usize::from(*tagged);
            }
            #[cfg(all(windows, feature = "metrics"))]
            Event::Output(id, image, _, _) if id == self.output() => {
                self.result_pixels.received(image)
            }
            _ => {}
        }
    }

    /// 收到图片并不等于已绘制。检查最终裁剪后的纹理网格，避免窗口在其他面板上也通过。
    pub fn meshes(&mut self, jobs: &[ClippedPrimitive], gallery: &Gallery) {
        let visible = |texture: TextureId| {
            jobs.iter().find_map(|job| {
                let Primitive::Mesh(mesh) = &job.primitive else {
                    return None;
                };
                if mesh.texture_id != texture || mesh.indices.is_empty() {
                    return None;
                }
                let bounds = mesh.calc_bounds();
                job.clip_rect
                    .intersects(bounds)
                    .then_some((bounds, job.clip_rect))
            })
        };
        let shown = |id: &str| {
            gallery
                .nodes
                .get(id)
                .and_then(|f| f.first())
                .and_then(|f| visible(f.thumb.id()))
        };
        let live = shown(self.sampler());
        let final_area = shown(self.output());
        #[cfg(all(windows, feature = "metrics"))]
        {
            self.live_pixels.visible(live);
            self.result_pixels.visible(final_area);
        }
        // 独立窗口始终停在根图。只计入采样中的可见色条顶点，完成后
        // 遗留的图库纹理或单纯收到 WebSocket 进度不会被算作绘制。
        self.bar_visible = self.exposed && self.first_job.is_some() && !self.ended && self.progress > 0. && jobs.iter().any(|job| {
            matches!(&job.primitive, Primitive::Mesh(m) if m.vertices.iter().any(|v| v.color == crate::canvas::EXECUTION_FILL && job.clip_rect.contains(v.pos)))
        });
        if live.is_some() {
            self.drawn = self.received;
        }
        self.final_image = final_area.is_some() && (!self.exposed || live.is_some());
    }

    /// 双层子图可能显示来源标签。只能排除同一路径在本帧实际绘制的标签。
    #[cfg(all(windows, feature = "metrics"))]
    pub fn source_badges(&mut self, badges: &std::collections::HashMap<String, egui::Rect>) {
        self.live_pixels.badge = badges.get(self.sampler()).copied();
        self.result_pixels.badge = badges.get(self.output()).copied();
    }

    /// 此时窗口仍由 CPU 持有。提交后可能拿到另一块底图，无法再校验本帧。
    #[cfg(all(windows, feature = "metrics"))]
    pub fn inspect_buffer(&mut self, dpi: f32, width: usize, buffer: &[[u8; 4]]) {
        self.live_pixels.inspect(dpi, width, buffer);
        self.result_pixels.inspect(dpi, width, buffer);
    }

    #[cfg(all(test, windows, feature = "metrics"))]
    pub(crate) fn nested_fixture() -> Self {
        Self {
            exposed: true,
            nested: true,
            checkpoint: true,
            megapixel: true,
            ..Self::default()
        }
    }
    #[cfg(all(test, windows, feature = "metrics"))]
    pub(crate) fn checked_images(&self) -> (usize, usize) {
        (self.live_pixels.frames, self.result_pixels.frames)
    }

    /// 仅在窗口缓冲提交成功、DXGI 已完成本帧采样后调用。
    #[cfg(all(windows, feature = "metrics"))]
    pub fn presented(&mut self) -> Result<()> {
        self.live_pixels.presented().context("实时预览")?;
        self.result_pixels.presented().context("成图缩略图")?;
        self.during_run += usize::from(self.first_job.is_some() && !self.ended);
        if self.last != self.drawn {
            self.last = self.drawn;
            self.shown += 1;
        }
        self.bar_frames += usize::from(self.bar_visible);
        self.presented_result |= self.final_image;
        Ok(())
    }

    pub fn verify(&self, gallery: &Gallery, status: &str) -> Result<()> {
        println!(
            "sampling_frames={} received={} metadata={} presented_previews={} progress={} final_visible={}",
            self.during_run,
            self.received,
            self.tagged,
            self.shown,
            self.progress,
            self.presented_result
        );
        ensure!(
            self.ended && !self.failed && self.first_job.is_some() && self.during_run > 0,
            "采样未完成 · {status}"
        );
        println!(
            "numbered_steps={} node_estimates={}",
            self.counted_steps.count_ones(),
            self.estimates
        );
        let [w, h] = self.resolution;
        println!("preview_size={w}x{h}");
        if self.exposed {
            println!(
                "exposed_parent={} live={} final={} both_presented={} progress_frames={}",
                if self.nested { 11 } else { 7 },
                self.sampler(),
                self.output(),
                self.presented_result,
                self.bar_frames
            );
            if self.nested {
                ensure!(self.bar_frames > 0, "嵌套采样期间未显示父节点进度");
            }
        }
        ensure!(
            w > 0
                && h > 0
                && if self.megapixel {
                    w == h
                } else {
                    w * 3 == h * 4
                },
            "预览宽高比不符"
        );
        let raw = gallery
            .text
            .get("6")
            .with_context(|| format!("未收到后端设备记录 · {status}"))?;
        let data: V = serde_json::from_str(raw)?;
        let device = if self.cuda { "cuda" } else { "cpu" };
        let matches = |k: &str| graph::text(&data[k]).split(':').next() == Some(device);
        println!("backend={data}");
        ensure!(
            matches("device")
                && matches("unet_device")
                && matches("decoder_device")
                // 显存不足时 CFG 正负分支分开前向，但采样事件仍必须恰好 8 个。
                && data["unet"].as_u64().is_some_and(|n| n==8 || self.checkpoint && (9..=16).contains(&n))
                && data["decoder"] == 1
                && data["cuda_allocated"]
                    .as_u64()
                    .is_some_and(|n| (n > 0) == self.cuda),
            "推理设备或前向计算次数不符"
        );
        ensure!(
            self.received == 8 && self.tagged == 8 && self.shown >= 2 && self.progress == 1.,
            "未覆盖完整的采样预览协议"
        );
        let frame = gallery
            .nodes
            .get(self.output())
            .and_then(|frames| frames.first())
            .and_then(|f| f.original.as_ref())
            .context("缺少解码结果")?;
        ensure!(
            self.presented_result
                && frame.size
                    == if self.megapixel {
                        [1024, 1024]
                    } else if self.checkpoint {
                        [512, 384]
                    } else {
                        [256, 192]
                    },
            "最终图片未显示或尺寸不符"
        );
        #[cfg(all(windows, feature = "metrics"))]
        {
            let live = &self.live_pixels;
            let result = &self.result_pixels;
            println!(
                "preview_window_pixels exact_rgb=true live_frames={} live_pixels={} final_frames={} final_pixels={} badge_excluded={}",
                live.frames,
                live.pixels,
                result.frames,
                result.pixels,
                live.excluded + result.excluded
            );
            ensure!(
                live.frames == self.shown && result.frames == 1,
                "窗口像素与提交的预览帧数不符"
            );
        }
        if self.nested && !self.checkpoint {
            frame.save(std::path::Path::new("target/tiny-cuda-nested-result.png"))?;
        } else if self.checkpoint {
            frame.save(std::path::Path::new(if self.megapixel {
                "target/checkpoint-1024-result.png"
            } else if self.exposed {
                "target/checkpoint-subgraph-result.png"
            } else {
                "target/checkpoint-result.png"
            }))?;
        }
        Ok(())
    }
}

#[test]
fn last_step_failure_does_not_wait_for_nonexistent_image() {
    let mut probe = Inference {
        received: 8,
        ..Default::default()
    };
    probe.observe(&Event::Error("decoder failed".into()));
    assert!(!probe.pending_frame());
    assert!(probe.verify(&Gallery::default(), "failed").is_err());
}

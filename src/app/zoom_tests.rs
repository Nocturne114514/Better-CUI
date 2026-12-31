//! 固定缩放轨迹，测量整张画布的字体图集更新。按节点类型定位，不打印文件名、
//! 节点 ID、提示词或模型名。回放使用空服务地址，所有用户文档仅在内存中读取。
use super::*;
use egui::{Pos2, RawInput, Rect, TextureId, ViewportId};

/// 每个场景从空图集开始。固定帧数和时间使快慢机器接收到完全相同的字号序列。
/// 只累计 egui 字体贴图，图片预览等用户纹理不计入；面积不等于常驻内存。
fn trace(doc: V, sub: Option<usize>, idx: usize, tag: &str) -> Result<()> {
    let mut a = App::new(doc, None, String::new());
    a.navigate(sub);
    a.canvas.fit = false;
    let rect = crate::canvas::bounds(&a.g()["nodes"][idx]);
    // 对大节点优先保留标题下面的第一批控件，不让中心落在空白或不可见区。
    let focus = rect.center().min(rect.min + vec2(480., 315.));
    let ctx = crate::native::Cpu::new().ctx;
    let (mut patches, mut area, mut peak) = (0, 0u64, 0);
    let mut shapes = 0;
    for step in 0..480 {
        let z = 0.75 + step as f32 / 958.;
        a.canvas.zoom = z;
        a.canvas.offset = egui::pos2(720., 450.) - focus * z;
        let mut input = RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(1440., 900.))),
            time: Some(step as f64 / 120.),
            ..Default::default()
        };
        input
            .viewports
            .get_mut(&ViewportId::ROOT)
            .unwrap()
            .native_pixels_per_point = Some(1.5);
        let mut out = ctx.run_ui(input, |ui| a.ui(ui));
        ensure!(
            out.pixels_per_point == 1.5 && a.canvas.zoom == z,
            "缩放轨迹异常"
        );
        shapes += out.shapes.len();
        if let Some(parts) = out.textures_delta.set.get(&TextureId::default()) {
            for patch in parts {
                let [w, h] = patch.image.resolution();
                let n = (w * h) as u64;
                patches += 1;
                area += n;
                peak = peak.max(n);
            }
        }
        // 这里没有光栅化阶段。处理完全部增量后显式释放，避免跨回放复用旧纹理。
        out.textures_delta.clear();
    }
    ensure!(
        a.doc == a.saved && a.serial == 0 && !a.working(),
        "回放修改了文档或发出了请求"
    );
    ensure!(patches > 0 && shapes > 0, "没有绘制");
    println!(
        "zoom_trace case={tag} frames=480 patches={patches} area={area} peak={peak} shapes={shapes} submitted=0"
    );
    Ok(())
}

#[test]
#[ignore = "每份示例放大 480 步，用户目录为可选只读对照"]
fn zoom_widget_atlas() -> Result<()> {
    let scenes = [
        ("board", crate::board::CLASS),
        ("director", crate::director::CLASS),
        ("lora-stack", extensions::LOADER),
        ("controls", crate::controls::EASY),
        ("rgseed", crate::rgseed::CLASS),
        ("prompts", extensions::PROMPTS),
        ("boxes", "CreateBoundingBoxes"),
        ("multi", "ImageBatchMulti"),
    ];
    for (tag, class) in scenes {
        let doc = load(&PathBuf::from(format!("examples/{tag}.json")))?;
        let idx = list(&doc["nodes"])
            .iter()
            .position(|n| n["type"] == class)
            .with_context(|| format!("示例 {tag} 中找不到 {class}"))?;
        trace(doc, None, idx, tag)?;
    }
    if let Some(folder) = std::env::var_os("BETTER_CUI_TEXT_WORKFLOWS") {
        let mut files = std::fs::read_dir(folder)?
            .map(|e| e.map(|e| e.path()))
            .collect::<std::io::Result<Vec<_>>>()?;
        files.retain(|p| {
            p.is_file()
                && p.extension()
                    .is_some_and(|s| s.eq_ignore_ascii_case("json"))
        });
        files.sort();
        for (i, path) in files.iter().enumerate() {
            let doc = load(path).map_err(|_| anyhow::anyhow!("第 {} 份文档读取失败", i + 1))?;
            for (j, g) in std::iter::once(&doc).chain(subgraphs(&doc)).enumerate() {
                // 一张画布只回放一次，同一个定义的 30 份提示词列表无需反复处理。
                if let Some(idx) = list(&g["nodes"]).iter().position(|n| {
                    n["type"] == "TextToList" || scenes.iter().any(|(_, class)| n["type"] == *class)
                }) {
                    let tag = format!("local-{}-{j}", i + 1);
                    trace(doc.clone(), j.checked_sub(1), idx, &tag)?;
                }
            }
        }
    }
    Ok(())
}

//! 首尾图片异步传输。只有点击上传并选中本地文件才发给用户配置的后端。
//! 关闭编辑页即丢弃接收端与全部缩略图，迟到结果不会落到其他画布或镜头。
use super::*;
use std::{
    collections::VecDeque,
    io::{Cursor, Read},
    path::Path,
    sync::mpsc,
};

type Preview = (V, egui::ColorImage);
struct Pending {
    shot: V,
    slot: &'static str,
    old: V,
    upload: bool,
    rx: mpsc::Receiver<Result<Preview>>,
}
#[derive(Default)]
pub(super) struct Pictures {
    base: Option<String>,
    pending: Option<Pending>,
    failed: std::collections::HashSet<String>,
    // 每张最多 256×256 RGBA，八张合计不超过 2 MiB 像素。
    thumbs: VecDeque<(String, egui::TextureHandle)>,
}

fn upload(base: &str, path: &Path) -> Result<Preview> {
    let name = path
        .file_name()
        .and_then(|s| s.to_str())
        .context("文件名无效")?;
    let mut data = Vec::new();
    std::fs::File::open(path)?
        .take((64 << 20) + 1)
        .read_to_end(&mut data)?;
    ensure!(data.len() <= 64 << 20, "图片超过 64 MiB");
    let (preview, [w, h]) = crate::backend::decode_scaled(&data, 256)?;
    let mime = image::guess_format(&data)?.to_mime_type();
    let file = crate::upload::post(base, name, mime, Cursor::new(data))?;
    Ok((json!({"imageFile":file,"width":w,"height":h}), preview))
}

fn fetch(base: &str, reference: V) -> Result<Preview> {
    let img = crate::mask::fetch(base, text(&reference["imageFile"]))?;
    let thumb = image::DynamicImage::ImageRgba8(img)
        .thumbnail(256, 256)
        .into_rgba8();
    let size = [thumb.width() as usize, thumb.height() as usize];
    Ok((
        reference,
        egui::ColorImage::from_rgba_unmultiplied(size, &thumb),
    ))
}

impl Editor {
    /// 自动预览只使用当前后端 LoadImage 已列出的输入文件。离线时不读取工作流
    /// 所写的本地路径。截图没有后续 UI 帧，显式 --server 下才同步预取两张图。
    pub(crate) fn poll_pictures(
        &mut self,
        ctx: &egui::Context,
        base: Option<&str>,
        catalog: &V,
        snapshot: bool,
    ) {
        if self.task != stills::MODE {
            return;
        }
        if self.pictures.base.as_deref() != base {
            self.pictures = Pictures {
                base: base.map(str::to_owned),
                ..Default::default()
            };
        }
        if !self.pictures.busy()
            && let Some(base) = base
        {
            let shot = &self.clips[self.selected].item;
            let options =
                crate::prompt::options(crate::prompt::spec(&catalog["LoadImage"], "image"));
            for slot in ["startImage", "endImage"] {
                let name = text(&shot[slot]["imageFile"]);
                if name.is_empty()
                    || self.pictures.failed.contains(name)
                    || self.pictures.thumbs.iter().any(|(k, _)| k == name)
                    || !options.iter().any(|o| o == name)
                {
                    continue;
                }
                if !snapshot {
                    self.pictures.start(ctx, shot, slot, None);
                    break;
                }
                match fetch(base, shot[slot].clone()) {
                    Ok((_, img)) => self.pictures.cache(ctx, name.into(), img),
                    Err(_) => {
                        self.pictures.failed.insert(name.into());
                    }
                }
            }
        }
        let Some(pending) = self.pictures.pending.take() else {
            return;
        };
        match pending.rx.try_recv() {
            Err(mpsc::TryRecvError::Empty) => {
                self.pictures.pending = Some(pending);
                ctx.request_repaint_after(std::time::Duration::from_millis(60));
            }
            Err(_) => self.error = "图片传输中断".into(),
            Ok(Err(e)) => {
                if !pending.upload {
                    self.pictures
                        .failed
                        .insert(text(&pending.old["imageFile"]).into());
                }
                self.error = format!("图片传输失败 · {e}");
                ctx.request_repaint();
            }
            Ok(Ok((reference, preview))) => {
                let Some(c) = self.clips.iter_mut().find(|c| c.item["id"] == pending.shot) else {
                    return;
                };
                if c.item[pending.slot] != pending.old {
                    return;
                }
                let name = text(&reference["imageFile"]).to_string();
                if pending.upload {
                    c.item[pending.slot] = reference;
                    self.dirty = true;
                }
                self.pictures.cache(ctx, name, preview);
                ctx.request_repaint();
                self.error.clear();
            }
        }
    }
}
impl Pictures {
    fn cache(&mut self, ctx: &egui::Context, name: String, preview: egui::ColorImage) {
        self.failed.remove(&name);
        let thumbs = &mut self.thumbs;
        thumbs.retain(|(k, _)| *k != name);
        if thumbs.len() == 8 {
            thumbs.pop_front();
        }
        thumbs.push_back((
            name,
            ctx.load_texture("director-shot", preview, egui::TextureOptions::LINEAR),
        ));
    }

    pub(super) fn busy(&self) -> bool {
        self.pending.is_some()
    }

    fn start(
        &mut self,
        ctx: &egui::Context,
        shot: &V,
        slot: &'static str,
        path: Option<std::path::PathBuf>,
    ) {
        let Some(base) = self.base.clone() else {
            return;
        };
        let (tx, rx) = mpsc::channel();
        let old = shot[slot].clone();
        self.pending = Some(Pending {
            shot: shot["id"].clone(),
            slot,
            old: old.clone(),
            upload: path.is_some(),
            rx,
        });
        let ctx = ctx.clone();
        std::thread::spawn(move || {
            let result = match path {
                Some(path) => upload(&base, &path),
                None => fetch(&base, old),
            };
            let _ = tx.send(result);
            ctx.request_repaint();
        });
    }

    /// 预览只读取指定后端 input 区的图片，工作流里的路径不会作为本地路径打开。
    pub(super) fn show(&mut self, ui: &mut egui::Ui, shot: &mut V, first: bool) -> bool {
        let mut changed = false;
        ui.columns(2, |cols| {
            for (ui, (slot, title)) in cols
                .iter_mut()
                .zip([("startImage", "首帧"), ("endImage", "尾帧")])
            {
                ui.push_id(slot, |ui| {
                    let name = text(&shot[slot]["imageFile"]);
                    ui.label(egui::RichText::new(title).strong());
                    let (r, _) = ui.allocate_exact_size(
                        vec2(ui.available_width().max(16.), 104.),
                        egui::Sense::hover(),
                    );
                    let p = ui.painter();
                    p.rect_filled(r, 5., C::from_gray(24));
                    if let Some((_, img)) = self.thumbs.iter().find(|(k, _)| k == name) {
                        let size = img.resolution_vec2();
                        let scale = (r.width() / size.x).min(r.height() / size.y);
                        p.image(
                            img.id(),
                            Rect::from_center_size(r.center(), size * scale),
                            Rect::from_min_max(egui::Pos2::ZERO, egui::pos2(1., 1.)),
                            C::WHITE,
                        );
                    } else {
                        let hint = if name.is_empty() {
                            "未设置".to_owned()
                        } else {
                            format!("{} × {}", shot[slot]["width"], shot[slot]["height"])
                        };
                        p.text(
                            r.center(),
                            Align2::CENTER_CENTER,
                            hint,
                            FontId::proportional(14.),
                            MUTED,
                        );
                    }
                    ui.add(
                        egui::Label::new(if name.is_empty() {
                            "可仅设置另一帧"
                        } else {
                            name
                        })
                        .truncate(),
                    )
                    .on_hover_text(name);
                    let has_image = !name.is_empty();
                    ui.horizontal_wrapped(|ui| {
                        let online = self.base.is_some() && !self.busy();
                        if ui
                            .add_enabled(online, egui::Button::new("上传图片…"))
                            .on_disabled_hover_text("需连接后端且没有待完成的上传")
                            .clicked()
                            && let Some(path) = rfd::FileDialog::new()
                                .add_filter("图片", &["png", "jpg", "jpeg", "webp"])
                                .pick_file()
                        {
                            self.start(ui.ctx(), shot, slot, Some(path));
                        }
                        if has_image
                            && ui
                                .add_enabled(online, egui::Button::new("载入预览"))
                                .clicked()
                        {
                            self.start(ui.ctx(), shot, slot, None);
                        }
                        if has_image
                            && ui
                                .add_enabled(!self.busy(), egui::Button::new("清除"))
                                .clicked()
                        {
                            shot[slot] = V::Null;
                            changed = true;
                        }
                    });
                });
            }
        });
        ui.horizontal_wrapped(|ui| {
            let both_empty = shot["startImage"].is_null() && shot["endImage"].is_null();
            if ui
                .add_enabled(!self.busy() && !both_empty, egui::Button::new("交换首尾帧"))
                .clicked()
            {
                let start = shot["startImage"].take();
                shot["startImage"] = shot["endImage"].take();
                shot["endImage"] = start;
                changed = true;
            }
            let mut continuity = !first && shot["continuityFromPrev"] == true;
            if ui
                .add_enabled(!first, egui::Checkbox::new(&mut continuity, "引用上一段"))
                .changed()
            {
                shot["continuityFromPrev"] = json!(continuity);
                changed = true;
            }
            if both_empty {
                ui.colored_label(C::LIGHT_YELLOW, "尚未设置图片");
            }
            if self.busy() {
                ui.spinner();
                ui.label("正在传输图片");
            }
        });
        ui.weak("上传立即写入后端输入目录，取消编辑只撤销镜头引用。");
        changed
    }
}

/// 仅向专用回环测试环境发送仓库自带的透明度样图。图片保存名以后端响应为准。
#[cfg(test)]
#[test]
fn director_stills_upload_and_fetch() -> Result<()> {
    let Ok(base) = std::env::var("BETTER_CUI_TEST_SERVER") else {
        return Ok(());
    };
    if base != "http://127.0.0.1:18189" {
        return Ok(());
    }
    let catalog = crate::backend::catalog(&base)?;
    if catalog[CLASS]["python_module"] != "custom_nodes.better_director_fixture" {
        return Ok(());
    }
    let (reference, preview) = upload(&base, Path::new("examples/alpha-check.png"))?;
    let (_, loaded) = fetch(&base, reference.clone())?;
    assert_eq!(preview.resolution(), loaded.resolution());
    assert!(preview.pixels() == loaded.pixels());
    assert!(preview.resolution().iter().all(|d| *d <= 256));
    println!(
        "director_stills_upload width={} height={} preview={:?} rgba=match",
        reference["width"],
        reference["height"],
        preview.resolution()
    );
    Ok(())
}

/// 镜头排序不影响迟到的上传结果，槽位已经被用户清除时则不能恢复旧引用。
#[cfg(test)]
#[test]
fn director_stills_async_identity_and_eviction() -> Result<()> {
    let doc = crate::graph::parse(include_str!("../../examples/director-stills.json"))?;
    let mut e = Editor::read(0, &doc["nodes"][0])?;
    let ctx = egui::Context::default();
    let base = "http://127.0.0.1:18189";
    e.pictures.base = Some(base.into());
    let old = e.clips[0].item["startImage"].clone();
    let shot = e.clips[0].item["id"].clone();
    e.transfer(2);
    for i in 0..2 {
        let (tx, rx) = mpsc::channel();
        e.pictures.pending = Some(Pending {
            shot: shot.clone(),
            slot: "startImage",
            old: old.clone(),
            upload: true,
            rx,
        });
        let p = json!({"imageFile":"test.png","width":8,"height":8});
        tx.send(Ok((p, egui::ColorImage::filled([8, 8], C::WHITE))))
            .unwrap();
        if i == 1 {
            e.clips[2].item["startImage"] = V::Null;
        }
        e.poll_pictures(&ctx, Some(base), &V::Null, false);
        if i == 0 {
            assert_eq!(e.clips[2].item["startImage"]["imageFile"], "test.png");
        } else {
            assert!(e.clips[2].item["startImage"].is_null());
        }
    }
    for i in 0..10 {
        e.pictures.cache(
            &ctx,
            i.to_string(),
            egui::ColorImage::filled([8, 8], C::WHITE),
        );
    }
    assert_eq!(e.pictures.thumbs.len(), 8);
    assert_eq!(e.pictures.thumbs[0].0, "2");
    e.poll_pictures(&ctx, None, &V::Null, false);
    assert!(e.pictures.thumbs.is_empty());
    Ok(())
}

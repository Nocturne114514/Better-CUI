//! 与原版 Mask Editor 的四张 clipspace 图片互通。三份辅助图上传成功后才提交
//! 最终图到节点。文件名必须成组，后端重命名任意一层时不能引用另一个同名任务。
use super::*;
use crate::{backend::Event, upload};

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Output {
    BaseMask,
    Paint,
    Painted,
    Composite,
}

impl Output {
    fn name(self, stamp: &str) -> String {
        let kind = match self {
            Self::BaseMask => "mask",
            Self::Paint => "paint",
            Self::Painted => "painted",
            Self::Composite => "painted-masked",
        };
        format!("clipspace-{kind}-{stamp}.png")
    }
}

impl Export {
    /// 独立彩绘层保留直通 alpha。合成先对底图的原始 RGB 绘制，最后才写入反向
    /// 遮罩，因而选满区域的颜色仍能被 LoadImage 的 IMAGE 输出读取。
    pub(super) fn encode(&self, kind: Output) -> Result<Vec<u8>> {
        let (w, h) = self.source.dimensions();
        let mut out = if kind == Output::Paint {
            RgbaImage::new(w, h)
        } else {
            (*self.source).clone()
        };
        if kind != Output::BaseMask {
            for (&(x, y), pixels) in &self.paint {
                for j in 0..TILE.min(h as usize - y) {
                    for i in 0..TILE.min(w as usize - x) {
                        let [r, g, b, a] = pixels[j * TILE + i];
                        if a == 0 {
                            continue;
                        }
                        let p = out.get_pixel_mut((x + i) as u32, (y + j) as u32);
                        if kind == Output::Paint {
                            p.0 = [r, g, b, a];
                        } else {
                            let [br, bg, bb, _] = p.0;
                            p.0[..3].copy_from_slice(&paint::mix([br, bg, bb], [r, g, b], a));
                        }
                    }
                }
            }
        }
        if kind != Output::Paint {
            for (p, m) in out.pixels_mut().zip(&self.mask) {
                p[3] = if kind == Output::Painted {
                    255
                } else {
                    255 - *m
                };
            }
        }
        let mut bytes = Cursor::new(Vec::new());
        out.write_to(&mut bytes, image::ImageFormat::Png)?;
        Ok(bytes.into_inner())
    }

    pub fn upload(&self, base: &str, sub: Option<String>, node: V) -> Result<Event> {
        if self.paint.is_empty() {
            let name = format!("better-cui-mask-{:016x}.png", rand::random::<u64>());
            return upload::bytes_to_node(base, &name, self.png()?, sub, node);
        }
        // 十进制微秒可被前端 parseInt 精确表示，避免短时间连续保存发生同名冲突。
        let stamp = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)?
            .as_micros()
            .to_string();
        for kind in [Output::BaseMask, Output::Paint, Output::Painted] {
            let name = kind.name(&stamp);
            let bytes = self.encode(kind)?;
            ensure!(bytes.len() <= 64 << 20, "辅助图大于 64 MiB，请导出到本地");
            let saved = upload::post(base, &name, "image/png", Cursor::new(bytes))?;
            ensure!(
                saved == name,
                "后端更改了图层文件名，未替换节点，请重新应用"
            );
        }
        let name = Output::Composite.name(&stamp);
        let event = upload::bytes_to_node(base, &name, self.png()?, sub, node)?;
        ensure!(
            matches!(&event,Event::Uploaded(_,_,saved,_,_) if *saved==name),
            "后端更改了合成图文件名，未替换节点，请重新应用"
        );
        Ok(event)
    }
}

/// 仅在用户明确打开编辑器时读取同目录的配套文件。兼容早期 clipspace 子目录
/// 和带 [input] 标记的控件，非标准后缀不会被截断到另一个文件组。
fn companions(name: &str) -> Option<[String; 2]> {
    let desc = descriptor(name).ok()?;
    if desc["type"] != "input" {
        return None;
    }
    let stamp = text(&desc["filename"])
        .strip_prefix("clipspace-painted-masked-")?
        .strip_suffix(".png")?;
    if stamp.is_empty() || !stamp.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let folder = text(&desc["subfolder"]);
    Some([Output::BaseMask, Output::Paint].map(|kind| {
        let file = kind.name(stamp);
        if folder.is_empty() {
            file
        } else {
            format!("{folder}/{file}")
        }
    }))
}

pub(super) fn load(base: &str, node: &V) -> Result<(RgbaImage, paint::Paint, bool)> {
    let Some([original, paint]) = companions(filename(node)) else {
        return Ok((download(base, node)?, Default::default(), false));
    };
    if let Ok(img) = fetch(base, &original)
        && let Ok(color) = fetch(base, &paint)
        && img.dimensions() == color.dimensions()
    {
        return Ok((img, paint::Paint::from_image(&color), false));
    }
    // 文件可能只复制了最后一张。保留合成结果，明确提示当前无法单独擦除旧笔迹。
    Ok((download(base, node)?, Default::default(), true))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn companions_accept_only_exact_input_groups() {
        assert_eq!(
            companions("clipspace/clipspace-painted-masked-1798520073919.png [input]").unwrap(),
            [
                "clipspace/clipspace-mask-1798520073919.png",
                "clipspace/clipspace-paint-1798520073919.png"
            ]
        );
        for name in [
            "clipspace-painted-masked-1 (1).png",
            "clipspace-painted-masked-1.png [output]",
            "clipspace-painted-masked-.png",
            "../clipspace-painted-masked-12.png",
        ] {
            assert!(companions(name).is_none());
        }
    }
}

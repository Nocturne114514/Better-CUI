//! 查看器原图 → 当前画布的 LoadImage。点击前不联网，收到实际文件名后才创建
//! 一次文档历史。撤销只影响工作流，不删除后端可能被其他工作流引用的文件。
use super::*;
use crate::gallery::{Destination, Still};
use crate::{canvas, upload};

/// 在工作线程与 UI 之间携带点击时的归属。子图以定义 ID 而非数组下标识别，
/// 即使另一张图恰好也有同号节点，响应也不能跨图生效。
pub(crate) struct Receipt {
    tab: u64,
    scope: Option<String>,
    original: Option<V>,
    still: Still,
    name: String,
}

fn available(meta: &V) -> bool {
    let image = prompt::spec(meta, "image");
    image[0].is_array() || image[0] == "COMBO"
}

/// 原件由查看器在解码时缓存。直接流式读取同一临时文件，避免从已经缩小的
/// 纹理重新编码，也不再次打开可能被用户替换过的本地路径。
fn post(base: &str, still: &Still) -> Result<String> {
    let src = &still.source;
    ensure!(src.media.is_none(), "只支持静态原图");
    let mime = match src.extension {
        "png" => "image/png",
        "jpg" => "image/jpeg",
        "webp" => "image/webp",
        _ => anyhow::bail!("不支持此图像格式"),
    };
    let file = std::fs::File::open(&src.path)?;
    ensure!(file.metadata()?.len() <= 64 << 20, "图片大于 64 MiB");
    let name = format!("Better-CUI-{}.{}", uuid::Uuid::new_v4(), src.extension);
    upload::post(base, &name, mime, file)
}

impl App {
    /// 只有一个可直接控制图像的加载器时才允许替换。提升为子图输入的
    /// 控件也有接线，修改其本地默认值会让预览与执行图使用不同图像。
    pub(super) fn selected_loader(&self) -> Option<&V> {
        let &[i] = self.canvas.selected.as_slice() else {
            return None;
        };
        let n = self.g()["nodes"].get(i)?;
        (n["type"] == "LoadImage"
            && !list(&n["inputs"]).iter().any(|p| {
                (p["name"] == "image" || p["widget"]["name"] == "image") && !p["link"].is_null()
            }))
        .then_some(n)
    }

    pub(super) fn start_preview_input(
        &mut self,
        still: Still,
        destination: Destination,
    ) -> Result<()> {
        self.require_server()?;
        ensure!(!self.base.is_empty(), "请先连接后端");
        ensure!(!self.busy, "请等待当前请求结束");
        let original = match destination {
            Destination::New => None,
            Destination::Selected => Some(
                self.selected_loader()
                    .context("请选择一个图像输入未接线的 LoadImage")?
                    .clone(),
            ),
        };
        let fetch = self.catalog.is_null();
        ensure!(
            fetch || available(&self.catalog["LoadImage"]),
            "当前后端缺少兼容的 LoadImage"
        );
        let tab = self.tabs.id();
        let scope = self.current_id();
        let tx = self.tx.clone();
        let base = self.base.clone();
        self.busy = true;
        self.gallery.notice = "正在上传原图…".into();
        self.status = self.gallery.notice.clone();
        std::thread::spawn(move || {
            let result = (|| {
                // 首次操作可能尚未请求目录。先确认目标节点存在，避免留下无用的上传。
                if fetch {
                    let catalog = backend::catalog(&base)?;
                    ensure!(
                        available(&catalog["LoadImage"]),
                        "当前后端缺少兼容的 LoadImage"
                    );
                    tx.send(Event::Catalog(catalog))
                        .map_err(|_| anyhow::anyhow!("窗口已关闭"))?;
                }
                let name = post(&base, &still)?;
                Ok(Box::new(Receipt {
                    tab,
                    scope,
                    original,
                    still,
                    name,
                }))
            })();
            let _ = tx.send(Event::PreviewInput(result));
        });
        Ok(())
    }

    /// 从可见区中心向右找到第一处不遮挡节点的空位。按左边缘排序后只需一次扫描，
    /// 已经避开的矩形不可能因继续右移而再次相交。
    fn new_loader(&self, name: &str) -> V {
        let center = self.canvas.world(self.canvas.viewport.center());
        let center = if center.is_finite() {
            center
        } else {
            Pos2::ZERO
        };
        let mut node = prompt::create("LoadImage", &self.catalog["LoadImage"], [0., 0.]);
        upload::assign(&mut node, name);
        let size = canvas::bounds(&node).size();
        let mut at = egui::Rect::from_center_size(center, size);
        let mut obstacles = self
            .geometry
            .as_ref()
            .map(|g| g.rects.clone())
            .unwrap_or_else(|| {
                list(&self.g()["nodes"])
                    .iter()
                    .map(canvas::bounds)
                    .collect()
            });
        for id in ["inputNode", "outputNode"] {
            obstacles.extend(canvas::boundary_rect(self.g(), id));
        }
        obstacles.sort_unstable_by(|a, b| a.left().total_cmp(&b.left()));
        for rect in obstacles {
            if rect.expand(24.).intersects(at) {
                at = at.translate(vec2(rect.right() + 32. - at.left(), 0.));
            }
        }
        // 工作流 pos 指向节点正文左上角，标题还要向上延伸 30。
        node["pos"] = json!([at.left(), at.top() + 30.]);
        node
    }

    fn apply_preview_input(&mut self, receipt: &Receipt) -> Result<()> {
        ensure!(
            self.tabs.id() == receipt.tab && self.current_id() == receipt.scope,
            "已离开原画布"
        );
        if let Some(before) = &receipt.original {
            let i = list(&self.g()["nodes"])
                .iter()
                .position(|n| n == before)
                .context("原节点已修改")?;
            self.checkpoint();
            upload::assign(&mut self.edit()["nodes"][i], &receipt.name);
            self.focus_in_graph(i);
        } else {
            ensure!(available(&self.catalog["LoadImage"]), "节点目录已改变");
            let node = self.new_loader(&receipt.name);
            self.insert_from_search(node, None)?;
            self.canvas.focus_node = self.canvas.selected.last().copied();
        }
        Ok(())
    }

    pub(super) fn finish_preview_input(
        &mut self,
        ctx: &egui::Context,
        result: Result<Box<Receipt>>,
    ) {
        self.busy = false;
        let receipt = match result {
            Ok(r) => r,
            Err(e) => {
                self.status = format!("原图上传失败 · {e:#}");
                self.gallery.notice = self.status.clone();
                return;
            }
        };
        if let Err(e) = self.apply_preview_input(&receipt) {
            self.status = format!("已上传 {}，{e}，未修改画布", receipt.name);
            self.gallery.notice = self.status.clone();
            return;
        }
        upload::remember_image(&mut self.catalog, &receipt.name);
        self.gallery.reuse_input(ctx, &receipt.name, receipt.still);
        self.status = format!("已用作输入 · {}", receipt.name);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;

    fn fixture() -> App {
        let mut a = App::new(empty_workflow(), None, String::new());
        a.catalog = json!({"LoadImage":{"input":{"required":{"image":[["old.png"],{"image_upload":true}]}},"output":["IMAGE","MASK"]}});
        a
    }

    fn still() -> Result<Still> {
        let mut bytes = std::io::Cursor::new(vec![]);
        image::RgbaImage::new(2, 1).write_to(&mut bytes, image::ImageFormat::Png)?;
        Ok(Still {
            source: Arc::new(crate::gallery::Original::store(bytes.get_ref(), [2, 1])?),
            pixels: Arc::new(egui::ColorImage::filled([2, 1], C::RED)),
        })
    }

    #[test]
    fn preview_input_offline_link_and_error_guards() -> Result<()> {
        let mut a = fixture();
        a.reconnect = Some("http://127.0.0.1:18189".into());
        assert!(a.start_preview_input(still()?, Destination::New).is_err());
        assert!(!a.working());
        a.reconnect = None;
        a.base = "http://127.0.0.1:18189".into();
        let mut loader = a.new_loader("old.png");
        loader["inputs"][0]["link"] = json!(12);
        insert(&mut a.doc, loader)?;
        a.canvas.selected = vec![0];
        let before = a.doc.clone();
        assert!(a.selected_loader().is_none());
        assert!(
            a.start_preview_input(still()?, Destination::Selected)
                .is_err()
        );
        a.catalog = json!({});
        assert!(a.start_preview_input(still()?, Destination::New).is_err());
        assert!(!a.working());
        a.busy = true;
        a.finish_preview_input(&Default::default(), Err(anyhow::anyhow!("测试错误")));
        assert!(a.gallery.notice.contains("测试错误"));
        assert!(!a.working() && a.undo.is_empty() && a.doc == before);
        Ok(())
    }

    #[test]
    fn preview_input_late_receipt_never_retargets() -> Result<()> {
        let mut a = fixture();
        let loader = a.new_loader("old.png");
        insert(&mut a.doc, loader)?;
        let mut r = Receipt {
            tab: a.tabs.id(),
            scope: None,
            original: Some(a.doc["nodes"][0].clone()),
            still: still()?,
            name: "folder/new.png".into(),
        };
        a.doc["nodes"][0]["title"] = json!("修改");
        let before = a.doc.clone();
        assert!(a.apply_preview_input(&r).is_err());
        r.original = None;
        r.scope = Some("deleted".into());
        assert!(a.apply_preview_input(&r).is_err());
        r.scope = None;
        r.tab += 1;
        assert!(a.apply_preview_input(&r).is_err());
        assert!(a.doc == before && a.undo.is_empty());
        Ok(())
    }

    #[test]
    fn preview_input_subgraph_shared_file_and_undo() -> Result<()> {
        let mut a = fixture();
        a.doc = parse(include_str!("../../examples/bindings.json"))?;
        a.navigate(Some(0));
        let before = a.doc.clone();
        let ctx = egui::Context::default();
        let first = still()?;
        let file = first.source.path.to_path_buf();
        let r = Receipt {
            tab: a.tabs.id(),
            scope: a.current_id(),
            original: None,
            still: first,
            name: "sub/new.png".into(),
        };
        a.finish_preview_input(&ctx, Ok(Box::new(r)));
        assert_eq!(a.doc["nodes"], before["nodes"]);
        let i = a.canvas.selected[0];
        let n = &a.g()["nodes"][i];
        assert_eq!(mask::filename(n), "sub/new.png");
        assert!(
            list(&a.g()["nodes"])[..i]
                .iter()
                .all(|other| !canvas::bounds(other).intersects(canvas::bounds(n)))
        );
        a.history(false);
        assert_eq!(a.doc, before);
        assert!(file.exists());
        a.clear_previews()?;
        assert!(!file.exists());
        Ok(())
    }

    #[test]
    fn preview_input_named_widgets_and_upload_placeholder() {
        for values in [
            json!(["old", "image"]),
            json!({"image":"old","upload":"image"}),
        ] {
            let mut n = json!({"type":"LoadImage","widgets_values":values,"widgets_values_named":{"image":"old","extra":5}});
            upload::assign(&mut n, "folder/actual.png");
            assert_eq!(mask::filename(&n), "folder/actual.png");
            assert_eq!(
                n["widgets_values_named"],
                json!({"image":"folder/actual.png","extra":5})
            );
            let v = &n["widgets_values"];
            assert!(v[1] == "image" || v["upload"] == "image");
        }
    }
}

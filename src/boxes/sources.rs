//! CreateBoundingBoxes 的执行结果分两部分。背景只在当前标签的 CPU 纹理中暂存，
//! 布局和上次收到的原始数组则必须能随工作流保存，并且能一次撤销。
use super::*;
use std::{
    collections::{BTreeMap, VecDeque},
    hash::{DefaultHasher, Hash, Hasher},
};

fn link<'a>(n: &'a V, name: &str) -> Option<&'a V> {
    list(&n["inputs"])
        .iter()
        .find(|p| p["name"] == name && !p["link"].is_null())
        .map(|p| &p["link"])
}

pub struct Stamp {
    scope: Option<usize>,
    index: usize,
    unique: bool,
    bindings: u64,
    fields: V,
    pub background: bool,
    pub regions: bool,
}

/// 只替换仍属于同一来源的布局。拖动节点位置不影响回包，接线变化、直接上游
/// 参数变化和父实例切换会令旧结果失效。重复实例可以分开看图，但无法分别写回定义。
fn stamp(doc: &V, id: &str) -> Option<Stamp> {
    let mut scope = None;
    let mut unique = true;
    let mut hash = DefaultHasher::new();
    let mut parts = id.split(':').peekable();
    for _ in 0..=24 {
        let part = parts.next()?;
        let g = graph(doc, scope);
        let mut found = list(&g["nodes"])
            .iter()
            .enumerate()
            .filter(|(_, n)| key(&n["id"]) == part);
        let (index, n) = found.next()?;
        if found.next().is_some() || part.is_empty() {
            return None;
        }
        for k in ["type", "inputs", "mode"] {
            n[k].hash(&mut hash);
        }
        for input in list(&n["inputs"]).iter().filter(|p| !p["link"].is_null()) {
            let l = list(&g["links"])
                .iter()
                .find(|l| slot(l, 0) == &input["link"])?;
            l.hash(&mut hash);
            if let Some(up) = list(&g["nodes"]).iter().find(|u| &u["id"] == slot(l, 1)) {
                for k in ["type", "inputs", "widgets_values", "mode"] {
                    up[k].hash(&mut hash);
                }
            }
        }
        if parts.peek().is_none() {
            let background = link(n, "background").is_some();
            let regions = link(n, "bboxes").is_some();
            if !known(n) || !(background || regions) {
                return None;
            }
            return Some(Stamp {
                scope,
                index,
                unique,
                bindings: hash.finish(),
                fields: n["widgets_values"].clone(),
                background,
                regions,
            });
        }
        n["widgets_values"].hash(&mut hash);
        let mut defs = subgraphs(doc)
            .iter()
            .enumerate()
            .filter(|(_, d)| d["id"] == n["type"]);
        scope = Some(defs.next()?.0);
        if defs.next().is_some() {
            return None;
        }
        unique &= std::iter::once(doc)
            .chain(subgraphs(doc))
            .flat_map(|g| list(&g["nodes"]))
            .filter(|u| u["type"] == n["type"])
            .take(2)
            .count()
            == 1;
    }
    None
}

pub type Requests = BTreeMap<String, Stamp>;
pub fn requests(doc: &V, history: &V) -> Requests {
    history["outputs"]
        .as_object()
        .into_iter()
        .flatten()
        .filter(|(_, v)| v["background_images"].is_array() || v["input_bboxes"].is_array())
        .filter_map(|(id, _)| Some((id.clone(), stamp(doc, id)?)))
        .collect()
}

pub struct Delivery {
    pub stamp: Stamp,
    pub background: Option<(egui::ColorImage, [usize; 2])>,
    pub incoming: Option<V>,
}

#[derive(Default)]
pub struct Cache(VecDeque<(String, V, egui::TextureHandle)>);
impl Cache {
    pub fn texture(&self, id: Option<&str>, n: &V) -> Option<egui::TextureId> {
        let (id, l) = (id?, link(n, "background")?);
        self.0
            .iter()
            .find(|(k, v, _)| k == id && v == l)
            .map(|x| x.2.id())
    }
    pub fn forget(&mut self, ids: &std::collections::BTreeSet<String>) {
        self.0.retain(|(k, _, _)| !ids.contains(k));
    }
    /// 调用方负责给文档打撤销点。纹理生命周期独立，回包太迟时不会覆盖新草稿。
    pub fn accept(
        &mut self,
        ctx: &egui::Context,
        doc: &V,
        id: String,
        d: Delivery,
    ) -> Option<(Option<usize>, usize, V)> {
        let current = stamp(doc, &id)?;
        if current.bindings != d.stamp.bindings {
            return None;
        }
        let n = &graph(doc, current.scope)["nodes"][current.index];
        let size = d.background.map(|(pixels, original)| {
            // 每个标签最多八张长边 1024 的缩略图。丢弃句柄即可通知软件光栅器回收。
            self.0.retain(|(k, _, _)| k != &id);
            if self.0.len() >= 8 {
                self.0.pop_front();
            }
            let tex = ctx.load_texture(format!("bbox-{id}"), pixels, egui::TextureOptions::LINEAR);
            self.0
                .push_back((id, link(n, "background").cloned().unwrap_or_default(), tex));
            original
        });
        if !current.unique || !d.stamp.unique || current.fields != d.stamp.fields {
            return None;
        }
        let next = update(n, size, d.incoming)?;
        Some((current.scope, current.index, next))
    }
}

/// 原版先等待图片自然尺寸，再处理新框。仅缩放当前编辑内容，last_incoming
/// 保持上游原始像素值，否则下一轮即使输入未变也会覆盖用户手工调整。
fn update(n: &V, size: Option<[usize; 2]>, incoming: Option<V>) -> Option<V> {
    let old = check(n).ok()?;
    if link(n, "last_incoming").is_some() {
        return None;
    }
    let mut next = n.clone();
    let v = next["widgets_values"].as_array_mut()?;
    if let Some(size) = size {
        let dims = size.map(|s| ((s + 8) / 16).max(1) * 16);
        let scale = vec2(dims[0] as f32, dims[1] as f32) / old;
        if scale != Vec2::splat(1.) {
            v[0] = json!(dims[0]);
            v[1] = json!(dims[1]);
            for b in v[2].as_array_mut()? {
                let r = bounds(b)?;
                let rect =
                    Rect::from_min_size((r.min.to_vec2() * scale).to_pos2(), r.size() * scale);
                set_bounds(b, rect);
            }
        }
    }
    if let Some(raw) = incoming
        && !list(&raw).is_empty()
        && v.get(3) != Some(&raw)
    {
        v[2] = raw.clone();
        if v.len() == 3 {
            v.push(raw);
        } else {
            v[3] = raw;
        }
        for b in v[2].as_array_mut()? {
            if b.is_object() && b["metadata"].is_null() {
                b["metadata"] = json!({"type":"obj","text":"","desc":"","palette":[]});
            }
        }
    }
    if v == n["widgets_values"].as_array()? {
        return None;
    }
    check(&next).ok()?;
    crate::prompt::sync_fields(
        &mut next,
        &["width", "height", "editor_state", "last_incoming"].map(String::from),
    );
    Some(next)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn box_source_scale_and_raw_input() {
        let mut n = json!({"type":CLASS,"widgets_values":[768,512,[]],"widgets_values_named":{}});
        let raw = json!([{"x":64,"y":96,"width":224,"height":352,"tag":"extension"}]);
        n = update(&n, Some([775, 505]), Some(raw.clone())).unwrap();
        assert_eq!(n["widgets_values"][3], raw);
        assert_eq!(n["widgets_values"][2][0]["metadata"]["type"], "obj");
        n["widgets_values"][2][0]["x"] = json!(96);
        let next = update(&n, Some([1528, 263]), Some(raw.clone())).unwrap();
        let v = &next["widgets_values"];
        assert_eq!(v[0], 1536);
        assert_eq!(v[1], 256);
        assert_eq!(v[2][0]["x"], 192);
        assert_eq!(v[2][0]["height"], 176);
        assert_eq!(v[3], raw);
        assert_eq!(v[2][0]["tag"], "extension");
        assert_eq!(next["widgets_values_named"]["width"], 1536);
        assert!(update(&next, None, Some(raw)).is_none());
        assert!(update(&next, None, Some(json!([false]))).is_none());
        assert!(update(&next, None, Some(json!([]))).is_none());
    }
    #[test]
    fn box_source_late_or_shared() {
        let doc = parse(include_str!("../../examples/boxes-input.json")).unwrap();
        let ctx = egui::Context::default();
        let deliver = |d: &V, id: &str| Delivery {
            stamp: stamp(d, id).unwrap(),
            background: Some((egui::ColorImage::filled([2, 2], C::BLUE), [768, 512])),
            incoming: Some(json!([{"x":1,"y":2,"width":10,"height":12}])),
        };
        let mut c = Cache::default();
        let mut edit = doc.clone();
        edit["nodes"][6]["widgets_values"][0] = json!("new input");
        assert!(
            c.accept(&ctx, &edit, "6".into(), deliver(&doc, "6"))
                .is_none()
        );
        assert!(c.0.is_empty());
        let mut edit = doc.clone();
        edit["nodes"][5]["widgets_values"][0] = json!(512);
        assert!(
            c.accept(&ctx, &edit, "6".into(), deliver(&doc, "6"))
                .is_none()
        );
        let mut g = doc;
        g["id"] = json!("layout");
        let mut outer = json!({"nodes":[{"id":1,"type":"layout"},{"id":2,"type":"layout"}],"definitions":{"subgraphs":[g]}});
        assert!(
            c.accept(&ctx, &outer, "2:6".into(), deliver(&outer, "2:6"))
                .is_none()
        );
        let n = &subgraphs(&outer)[0]["nodes"][5];
        assert!(c.texture(Some("2:6"), n).is_some() && c.texture(Some("1:6"), n).is_none());
        c.forget(&["2:6".to_string()].into());
        assert!(c.texture(Some("2:6"), n).is_none());
        outer["nodes"].as_array_mut().unwrap().pop();
        assert!(
            c.accept(&ctx, &outer, "1:6".into(), deliver(&outer, "1:6"))
                .is_some()
        );
    }
}

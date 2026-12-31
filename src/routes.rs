//! LiteGraph 的几何分线点不参与执行，与可执行图中需要穿透的 Reroute 节点不同。
//! v0.4 在 extra.linkExtensions 中记录末端，v1 将 parentId 放在线对象上。
//! 编辑时统一展开为从源到目标的路径，再重建点的反向引用，保留共享前缀。
pub(crate) mod floating;
pub(crate) mod transfer;
pub(crate) mod upstream;
use crate::graph::*;
use anyhow::{Context, Result, ensure};
use egui::{Pos2, Vec2};
use serde_json::{Value as V, json};
use std::collections::{HashMap, HashSet};

/// end 是本段终止处的分线点；None 表示终止于输入插槽。
#[derive(Clone, Copy, Debug)]
pub struct Piece {
    pub edge: usize,
    pub end: Option<u64>,
}

#[derive(Default)]
pub struct Routes {
    pub points: Vec<V>,
    pub paths: Vec<Vec<u64>>,
    pub floating: Vec<floating::Floating>,
}

fn modern(g: &V) -> bool {
    list(&g["links"])
        .first()
        .map_or(num(&g["version"]) >= 1., V::is_object)
}

fn table(g: &V) -> &V {
    if modern(g) { g } else { &g["extra"] }
}

/// 只读几何遍历不依赖链接是否完整，悬空点也参与分组的边界计算。
pub(crate) fn geometry_points(g: &V) -> &[V] {
    list(&table(g)["reroutes"])
}

/// 选区随展开和粘贴结果更新。只选新分配的点，避免下次拖动挪走父图原有的路径。
pub fn point_ids(g: &V) -> HashSet<u64> {
    list(&table(g)["reroutes"])
        .iter()
        .filter_map(|p| p["id"].as_u64())
        .collect()
}

pub fn present(g: &V) -> bool {
    !list(&g["floatingLinks"]).is_empty()
        || !list(&table(g)["reroutes"]).is_empty()
        || !list(&table(g)["linkExtensions"]).is_empty()
        || (modern(g) && list(&g["links"]).iter().any(|l| !l["parentId"].is_null()))
}

/// 原版在整份工作流中分配分线点编号。仅检查局部图会让父子图同号，
/// 重新装载时原版会修改子图的编号。旧文档没有 state，也必须扫描实际使用的编号。
pub(crate) fn next_id(doc: &V) -> Result<u64> {
    let mut last = 0;
    for g in std::iter::once(doc).chain(subgraphs(doc)) {
        last = last.max(g["state"]["lastRerouteId"].as_u64().unwrap_or_default());
        for p in list(&table(g)["reroutes"]) {
            last = last.max(positive(&p["id"])?);
        }
    }
    last.checked_add(1).context("分线点编号耗尽")
}

fn positive(v: &V) -> Result<u64> {
    v.as_u64().filter(|id| *id > 0).context("分线点编号无效")
}

fn parent(v: &V) -> Result<Option<u64>> {
    if v["parentId"].is_null() {
        Ok(None)
    } else {
        positive(&v["parentId"]).map(Some)
    }
}

fn set_parent(v: &mut V, id: Option<u64>) {
    if let Some(id) = id {
        v["parentId"] = json!(id);
    } else if let Some(map) = v.as_object_mut() {
        map.shift_remove("parentId");
    }
}

pub(crate) fn position(pos: Pos2) -> Result<V> {
    ensure!(pos.x.abs() < 1e8 && pos.y.abs() < 1e8, "分线点坐标超出范围");
    Ok(json!([pos.x, pos.y]))
}

impl Routes {
    /// 严格校验后才允许结构修改。消耗反向引用集合也为异常环和恶意长链限定遍历次数。
    pub fn read(g: &V) -> Result<Self> {
        let items = table(g);
        let links = list(&g["links"]);
        let points = list(&items["reroutes"]);
        let mut by_id = HashMap::new();
        let mut membership = HashSet::new();
        for p in points {
            let id = positive(&p["id"])?;
            ensure!(by_id.insert(id, p).is_none(), "分线点编号重复");
            ensure!(
                p["pos"][0].is_number() && p["pos"][1].is_number(),
                "分线点坐标无效"
            );
            position(pair(&p["pos"]).into())?;
            // 悬空路径不在 linkIds 中。读完独立的 floatingLinks 后再检查孤立点。
            let ids = list(&p["linkIds"]);
            for e in ids {
                ensure!(membership.insert((id, key(e))), "分线点重复引用连线");
            }
        }
        let mut extensions = HashMap::new();
        if !modern(g) {
            for ext in list(&items["linkExtensions"]) {
                if let Some(id) = parent(ext)? {
                    ensure!(
                        extensions.insert(key(&ext["id"]), id).is_none(),
                        "重复的连线扩展"
                    );
                }
            }
        }
        let mut origins = HashMap::new();
        let mut paths = vec![vec![]; links.len()];
        for (i, l) in links.iter().enumerate() {
            let link = key(slot(l, 0));
            let mut at = if l.is_object() {
                parent(l)?
            } else {
                extensions.remove(&link)
            };
            while let Some(id) = at {
                let p = by_id.get(&id).context("找不到分线点")?;
                ensure!(
                    membership.remove(&(id, link.clone())),
                    "分线点路径循环或引用不一致"
                );
                let src = (slot(l, 1), slot(l, 2));
                ensure!(
                    origins.entry(id).or_insert(src) == &src,
                    "分线点连接了不同的上游"
                );
                paths[i].push(id);
                at = parent(p)?;
            }
            paths[i].reverse();
        }
        ensure!(
            extensions.is_empty() && membership.is_empty(),
            "分线点引用了不存在的连线"
        );
        let floating = floating::read(g, &by_id, &origins)?;
        Ok(Self {
            points: points.to_vec(),
            paths,
            floating,
        })
    }

    /// 只更新路径相关字段。非路径扩展（例如用户指定的连线标签）不能随末端移除。
    pub(crate) fn write(mut self, g: &mut V) -> Result<()> {
        let v1 = modern(g);
        let links = list(&g["links"]);
        ensure!(links.len() == self.paths.len(), "连线数量已改变");
        let mut refs: HashMap<u64, Vec<V>> = HashMap::new();
        let mut parents = HashMap::new();
        let mut ends = vec![];
        for (l, path) in links.iter().zip(&self.paths) {
            let mut prev = None;
            for &id in path {
                ensure!(
                    parents.entry(id).or_insert(prev) == &prev,
                    "共享分线点的来向冲突"
                );
                refs.entry(id).or_default().push(slot(l, 0).clone());
                prev = Some(id);
            }
            ends.push((slot(l, 0).clone(), prev));
        }
        let tips = floating::index(&self.floating, &mut parents)?;
        self.points
            .retain(|p| p["id"].as_u64().is_some_and(|id| parents.contains_key(&id)));
        for p in &mut self.points {
            let id = positive(&p["id"])?;
            p["linkIds"] = V::Array(refs.remove(&id).unwrap_or_default());
            if let Some(&out) = tips.get(&id) {
                p["floating"]["slotType"] = json!(if out { "output" } else { "input" });
            } else if let Some(map) = p.as_object_mut() {
                map.shift_remove("floating");
            }
            set_parent(p, parents[&id]);
        }
        ensure!(
            refs.is_empty() && parents.len() == self.points.len(),
            "路径含未知分线点"
        );
        if !self.floating.is_empty() || g["floatingLinks"].is_array() {
            let mut links = vec![];
            for mut f in self.floating {
                f.link["parentId"] = json!(f.path.last());
                links.push(f.link);
            }
            g["floatingLinks"] = V::Array(links);
        }
        if v1 {
            let last = self.points.iter().filter_map(|p| p["id"].as_u64()).fold(
                g["state"]["lastRerouteId"].as_u64().unwrap_or_default(),
                u64::max,
            );
            if g["state"].is_null() {
                g["state"] = json!({});
            }
            ensure!(g["state"].is_object(), "无效的工作流计数器");
            g["state"]["lastRerouteId"] = json!(last);
            for (l, (_, id)) in g["links"]
                .as_array_mut()
                .context("缺少连线")?
                .iter_mut()
                .zip(ends)
            {
                ensure!(l.is_object(), "连线格式混用");
                set_parent(l, id);
            }
            g["reroutes"] = V::Array(self.points);
        } else {
            if g["extra"].is_null() {
                g["extra"] = json!({});
            }
            ensure!(g["extra"].is_object(), "无效的工作流扩展");
            let mut ext = list(&g["extra"]["linkExtensions"]).to_vec();
            for e in &mut ext {
                set_parent(e, None);
            }
            for (link, id) in ends {
                if let Some(id) = id {
                    if let Some(e) = ext.iter_mut().find(|e| e["id"] == link) {
                        set_parent(e, Some(id));
                    } else {
                        ext.push(json!({"id":link,"parentId":id}));
                    }
                }
            }
            ext.retain(|e| e.as_object().is_none_or(|m| m.len() > 1));
            g["extra"]["linkExtensions"] = V::Array(ext);
            g["extra"]["reroutes"] = V::Array(self.points);
        }
        Self::read(g)?;
        Ok(())
    }

    fn index(&self, seg: Piece) -> Result<usize> {
        let route = self
            .paths
            .get(seg.edge)
            .or_else(|| {
                self.floating
                    .get(seg.edge.saturating_sub(self.paths.len()))
                    .map(|f| &f.path)
            })
            .context("连线已不存在")?;
        match seg.end {
            Some(id) => route.iter().position(|&x| x == id).context("线段已变化"),
            None => Ok(route.len()),
        }
    }
}

/// 对共用线段插入时，所有通往同一终点的分支共享新点。
pub fn insert(doc: &V, sub: Option<usize>, seg: Piece, pos: Pos2) -> Result<(V, u64)> {
    let g = graph(doc, sub);
    let mut routes = Routes::read(g)?;
    let at = routes.index(seg)?;
    let id = next_id(doc)?;
    routes.points.push(json!({"id":id,"pos":position(pos)?}));
    for (i, path) in routes
        .paths
        .iter_mut()
        .chain(routes.floating.iter_mut().map(|f| &mut f.path))
        .enumerate()
    {
        if i == seg.edge || seg.end.is_some_and(|end| path.get(at) == Some(&end)) {
            path.insert(at, id);
        }
    }
    let mut updated = g.clone();
    routes.write(&mut updated)?;
    Ok((updated, id))
}

/// 删除几何点只拼接前后两段，不删除节点之间的逻辑连接。
pub fn remove(g: &mut V, ids: &HashSet<u64>) -> Result<()> {
    let mut routes = Routes::read(g)?;
    ensure!(
        routes
            .points
            .iter()
            .filter(|p| p["id"].as_u64().is_some_and(|id| ids.contains(&id)))
            .count()
            == ids.len(),
        "分线点已不存在"
    );
    // 删除末端表示丢弃这条悬空线。删除中间点只缩短路径。
    routes
        .floating
        .retain(|f| f.path.last().is_some_and(|x| !ids.contains(x)));
    for path in routes
        .paths
        .iter_mut()
        .chain(routes.floating.iter_mut().map(|f| &mut f.path))
    {
        path.retain(|x| !ids.contains(x));
    }
    routes.write(g)
}

/// 先验证整个选区的坐标，避免部分点已经移动才发现另一个点超出范围。
pub fn translate(g: &mut V, ids: &HashSet<u64>, delta: Vec2) -> Result<()> {
    map_positions(g, ids, |p| p + delta)
}

/// 平移和网格吸附共享同一套 ID 校验，避免旧版和 v1 表位置不同导致漏掉分线点。
pub(crate) fn map_positions(
    g: &mut V,
    ids: &HashSet<u64>,
    map: impl Fn(Pos2) -> Pos2,
) -> Result<()> {
    let items = if modern(g) { g } else { &mut g["extra"] };
    let points = items
        .get_mut("reroutes")
        .and_then(V::as_array_mut)
        .context("分线点已不存在")?;
    let mut changes = vec![];
    for (i, p) in points.iter().enumerate() {
        if p["id"].as_u64().is_some_and(|id| ids.contains(&id)) {
            changes.push((i, position(map(Pos2::from(pair(&p["pos"]))))?));
        }
    }
    ensure!(changes.len() == ids.len(), "分线点已不存在");
    for (i, pos) in changes {
        points[i]["pos"] = pos;
    }
    Ok(())
}

/// 分线搜索和实际接线必须沿同一个源端口取类型，尤其是子图输入边界。
pub fn origin(g: &V, seg: Piece) -> Result<Endpoint> {
    let l = &g["links"][seg.edge];
    let src = slot(l, 1);
    let node = if src == &g["inputNode"]["id"] {
        None
    } else {
        Some(
            list(&g["nodes"])
                .iter()
                .position(|n| &n["id"] == src)
                .context("缺少上游节点")?,
        )
    };
    Ok((node, port(l, 2)?))
}

/// Shift 从点或线段引出一条新分支。仅继承拖动起点之前的路径，目标若已有连线，
/// 由 wire 先检查类型再替换。使用旧边 ID 重建索引，避免删除导致数组下标漂移。
pub fn branch(g: &mut V, seg: Piece, include_end: bool, dest: Endpoint) -> Result<()> {
    let mut routes = Routes::read(g)?;
    let len = routes.index(seg)? + usize::from(include_end && seg.end.is_some());
    let prefix = routes.paths[seg.edge][..len].to_vec();
    let source = origin(g, seg)?;
    let mut old: HashMap<_, _> = list(&g["links"])
        .iter()
        .zip(routes.paths)
        .map(|(l, p)| (key(slot(l, 0)), p))
        .collect();
    wire(g, source, dest)?;
    routes.paths = list(&g["links"])
        .iter()
        .map(|l| {
            old.remove(&key(slot(l, 0)))
                .unwrap_or_else(|| prefix.clone())
        })
        .collect();
    if !routes.points.is_empty() {
        routes.write(g)?;
    }
    verify_links(g)
}

/// 普通断线、替换和节点删除也必须清理路径。在分支共享前缀时只移除当前边的 ID。
pub fn forget(g: &mut V, link: &V) {
    if !present(g) {
        return;
    }
    let keep = floating::used(g);
    let items = if modern(g) { g } else { &mut g["extra"] };
    if let Some(ext) = items.get_mut("linkExtensions").and_then(V::as_array_mut) {
        ext.retain(|e| e["id"] != *link);
    }
    if let Some(points) = items.get_mut("reroutes").and_then(V::as_array_mut) {
        points.retain_mut(|p| {
            let Some(ids) = p.get_mut("linkIds").and_then(V::as_array_mut) else {
                return true;
            };
            let len = ids.len();
            ids.retain(|v| v != link);
            len == ids.len()
                || !ids.is_empty()
                || p["id"].as_u64().is_some_and(|id| keep.contains(&id))
                || !p["floating"].is_null()
                || !list(&p["floatingLinkIds"]).is_empty()
        });
    }
}

/// 片段仅携带两端都在选区中的路径。write 会去掉没有引用的点，并重建共享点的 linkIds。
pub fn subset(g: &V, fragment: &mut V) -> Result<()> {
    if !present(g) {
        return Ok(());
    }
    let mut routes = Routes::read(g)?;
    let mut paths: HashMap<_, _> = list(&g["links"])
        .iter()
        .zip(routes.paths)
        .map(|(l, p)| (key(slot(l, 0)), p))
        .collect();
    routes.paths = list(&fragment["links"])
        .iter()
        .map(|l| paths.remove(&key(slot(l, 0))).context("缺少片段路径"))
        .collect::<Result<_>>()?;
    routes.floating.retain(|f| {
        list(&fragment["nodes"])
            .iter()
            .any(|n| &n["id"] == f.owner())
    });
    routes.write(fragment)
}

/// 粘贴已按片段顺序追加新边，需要同时重新分配分线点 ID，避免与原图共用实体。
/// 即使两边格式不同，也只交换路径，存储字段由目标图的版本决定。
pub fn append(doc: &V, g: &mut V, fragment: &V, before: usize, delta: Vec2) -> Result<()> {
    if !present(fragment) {
        return Ok(());
    }
    let mut src = Routes::read(fragment)?;
    let mut dst = Routes::read(g)?;
    ensure!(
        dst.paths.len() == before + src.paths.len(),
        "片段多次连接了同一输入"
    );
    let first = next_id(doc)?;
    let mut ids = HashMap::new();
    for (i, mut p) in src.points.into_iter().enumerate() {
        let id = first.checked_add(i as u64).context("分线点编号耗尽")?;
        ids.insert(positive(&p["id"])?, id);
        p["id"] = json!(id);
        p["pos"] = position(Pos2::from(pair(&p["pos"])) + delta)?;
        dst.points.push(p);
    }
    for (path, old) in dst.paths[before..].iter_mut().zip(src.paths) {
        *path = old.iter().map(|id| ids[id]).collect();
    }
    // 粘贴节点按片段原顺序追加，悬空边外侧没有可供映射的目标节点。
    let offset = list(&g["nodes"])
        .len()
        .checked_sub(list(&fragment["nodes"]).len())
        .context("片段节点数错误")?;
    for mut f in src.floating.drain(..) {
        let i = list(&fragment["nodes"])
            .iter()
            .position(|n| &n["id"] == f.owner())
            .context("悬空线缺少固定端")?;
        f.remap(g, offset + i)?;
        for id in &mut f.path {
            *id = ids[id];
        }
        dst.floating.push(f);
    }
    dst.write(g)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::clipboard;
    use egui::{pos2, vec2};
    #[test]
    fn shared_prefix_survives_copy_splice_and_disconnect() {
        let mut g = parse(crate::SAMPLE).unwrap();
        let mut seg = Piece { edge: 1, end: None };
        let id;
        (g, id) = insert(&g, None, seg, pos2(400., 75.)).unwrap();
        seg.end = Some(id);
        branch(&mut g, seg, true, (Some(4), 1)).unwrap();
        let first;
        (g, first) = insert(&g, None, seg, pos2(325., 50.)).unwrap();
        let routes = Routes::read(&g).unwrap();
        assert_eq!(routes.paths[1], [first, id]);
        assert_eq!(routes.paths.last().unwrap(), &vec![first, id]);
        let data = clipboard::copy(&g, &[0, 4]).unwrap();
        let (mut pasted, _) = clipboard::paste(&g, None, &data.to_string(), None).unwrap();
        verify_links(&pasted).unwrap();
        let r = Routes::read(&pasted).unwrap();
        assert_eq!(r.points.len(), 4);
        assert_eq!(pair(&r.points[2]["pos"]), [432., 107.]);
        assert_eq!(r.paths[5], r.paths[6]);
        assert_ne!(r.paths[1], r.paths[5]);
        remove(&mut pasted, &HashSet::from([first])).unwrap();
        disconnect(&mut pasted, &json!(2));
        let r = Routes::read(&pasted).unwrap();
        assert_eq!(r.points.len(), 3);
        assert_eq!(r.points[0]["linkIds"], json!([6]));
        assert!(r.points[0]["parentId"].is_null());
        verify_links(&pasted).unwrap();
    }

    #[test]
    fn route_cycle_and_stale_refs_rejected_without_writes() {
        let mut g = parse(include_str!("../examples/reroutes.json")).unwrap();
        g["extra"]["reroutes"][0]["parentId"] = json!(2);
        let before = g.clone();
        assert!(remove(&mut g, &HashSet::from([2])).is_err());
        assert_eq!(g, before);
        assert!(
            crate::route_view::Lines::build(&g, &vec![None; list(&g["links"]).len()], |_, _, _| {
                None
            })
            .invalid
        );
        g["extra"]["reroutes"][0]["parentId"] = V::Null;
        g["extra"]["reroutes"][0]["linkIds"] = json!([900]);
        assert!(Routes::read(&g).is_err());
        assert!(translate(&mut g, &HashSet::from([3]), vec2(f32::INFINITY, 0.)).is_err());
    }
}

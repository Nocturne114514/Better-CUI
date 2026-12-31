//! Ctrl+Shift+V 的上游连线。只在显式请求时读取选区外的边。
//! 复制时只记录端点、外观和选中的分线点，不复制上游节点的参数。
use super::*;
use crate::routes::Routes;

/// 保留普通粘贴的诱导子图。原版 HTML 将这些边放进 links，纯文本则单独存放，
/// 让不认识新字段的旧版 Better-CUI 仍能粘贴选区内部。
pub(super) fn capture(g: &V, fragment: &mut V, selected: &HashSet<u64>) -> Result<()> {
    let ids: HashSet<_> = list(&fragment["nodes"])
        .iter()
        .map(|n| key(&n["id"]))
        .collect();
    let mut links = Vec::new();
    let mut included = HashSet::new();
    let routes = Routes::read(g)?;
    for (l, path) in list(&g["links"]).iter().zip(&routes.paths) {
        if ids.contains(&key(slot(l, 1))) || !ids.contains(&key(slot(l, 3))) {
            continue;
        }
        let mut entry = exchange::link_object(g, l);
        if let Some(last) = path.last() {
            entry["parentId"] = json!(last);
            included.extend(
                path.iter()
                    .rev()
                    .take_while(|id| selected.contains(*id))
                    .copied(),
            );
        }
        links.push(entry);
    }
    if !links.is_empty() {
        fragment["inputLinks"] = V::Array(links);
        fragment["inputReroutes"] = V::Array(
            routes
                .points
                .into_iter()
                .filter(|p| p["id"].as_u64().is_some_and(|id| included.contains(&id)))
                .collect(),
        );
    }
    Ok(())
}

struct Edge {
    link: V,
    source: Endpoint,
    target: (String, usize),
    // 原图中共用的前缀保持原位，选区内的后缀要分配新编号并跟随落点平移。
    prefix: Vec<u64>,
    suffix: Vec<u64>,
}

#[derive(Default)]
pub(super) struct Plan {
    edges: Vec<Edge>,
    pub points: Vec<V>,
    pub skipped: usize,
}

impl Plan {
    /// 必须在插入副本前解析来源。否则上游已被删除时，刚分配的新编号
    /// 有可能撞上旧来源编号，意外把两个副本连接起来。
    pub fn read(g: &V, fragment: &V) -> Result<Self> {
        let local = fragment["format"] == "Better-CUI/1";
        let links = list(&fragment[if local { "inputLinks" } else { "links" }]);
        let mut plan = Self::default();
        if links.is_empty() {
            return Ok(plan);
        }
        let sources: HashMap<_, _> = list(&g["nodes"])
            .iter()
            .enumerate()
            .map(|(i, n)| (key(&n["id"]), i))
            .collect();
        let targets: HashMap<_, _> = list(&fragment["nodes"])
            .iter()
            .map(|n| (key(&n["id"]), n))
            .collect();
        let points = list(&fragment[if local { "inputReroutes" } else { "reroutes" }]);
        let mut copied = HashMap::new();
        for point in points {
            let id = point["id"]
                .as_u64()
                .filter(|i| *i > 0)
                .context("分线点编号无效")?;
            ensure!(copied.insert(id, point).is_none(), "分线点编号重复");
        }
        let existing = Routes::read(g)?;
        let mut anchors = HashMap::new();
        for (link, path) in list(&g["links"]).iter().zip(&existing.paths) {
            for (i, id) in path.iter().enumerate() {
                anchors.insert(*id, (link, &path[..=i]));
            }
        }
        let mut used = HashSet::new();
        let mut steps = 0usize;
        for link in links {
            ensure!(
                link.is_object()
                    && (link["origin_id"].is_string() || link["origin_id"].is_number()),
                "无效剪贴板来源"
            );
            let source = key(&link["origin_id"]);
            let target = key(&link["target_id"]);
            // 内部边仍由 paste_nodes 使用副本 ID 连接。永不改动选区外的输入。
            if targets.contains_key(&source) || !targets.contains_key(&target) {
                continue;
            }
            let (o, i) = (port(link, 2)?, port(link, 4)?);
            // 子图的入口没有普通节点，但也可在当前子图继续分支。
            let a = sources.get(&source).copied();
            if a.is_none() && g["inputNode"]["id"] != link["origin_id"] {
                plan.skipped += 1;
                continue;
            }
            let from = endpoint_port(g, (a, o), true);
            let to = &targets[&target]["inputs"][i];
            if !from.is_object()
                || !to.is_object()
                || !compatible(text(&from["type"]), text(&to["type"]))
            {
                plan.skipped += 1;
                continue;
            }
            let mut suffix = Vec::new();
            let mut parent = link["parentId"].as_u64();
            while let Some(id) = parent
                && let Some(point) = copied.get(&id)
            {
                steps += 1;
                ensure!(
                    suffix.len() < copied.len() && steps <= 1_000_000,
                    "分线点路径循环或过长"
                );
                suffix.push(id);
                used.insert(id);
                parent = point["parentId"].as_u64();
            }
            suffix.reverse();
            // 同号分线点可能属于另一个文档。只有原来的输出槽仍提供这条路径，
            // 才能把新边接到该点。失效时保留与真实上游之间的直接连接。
            let mut prefix = vec![];
            if let Some((old, path)) = parent.and_then(|p| anchors.get(&p))
                && key(slot(old, 1)) == source
                && port(old, 2)? == o
            {
                steps += path.len();
                ensure!(steps <= 1_000_000, "分线点路径过长");
                prefix.extend_from_slice(path);
            }
            plan.edges.push(Edge {
                link: link.clone(),
                source: (a, o),
                target: (target, i),
                prefix,
                suffix,
            });
        }
        plan.points = points
            .iter()
            .filter(|p| p["id"].as_u64().is_some_and(|id| used.contains(&id)))
            .cloned()
            .collect();
        Ok(plan)
    }

    /// 内部边和悬空线已完成编号。这里只给新节点的空闲输入加边，
    /// 所有变更都落在事务副本中，校验失败时调用方直接丢弃。
    pub fn apply(
        self,
        doc: &V,
        original: &V,
        g: &mut V,
        map: &HashMap<String, usize>,
        delta: [f32; 2],
    ) -> Result<()> {
        if self.edges.is_empty() {
            return Ok(());
        }
        let mut routes = Routes::read(g)?;
        let mut ids = HashMap::new();
        if !self.points.is_empty() {
            let first = crate::routes::next_id(doc)?.max(crate::routes::next_id(g)?);
            for (i, mut p) in self.points.into_iter().enumerate() {
                let id = first.checked_add(i as u64).context("分线点编号耗尽")?;
                ids.insert(p["id"].as_u64().context("无效分线点")?, id);
                ensure!(
                    p["pos"][0].is_number() && p["pos"][1].is_number(),
                    "分线点位置无效"
                );
                let xy = egui::Pos2::from(pair(&p["pos"])) + egui::Vec2::from(delta);
                p["id"] = json!(id);
                p["pos"] = crate::routes::position(xy)?;
                routes.points.push(p);
            }
        }
        for edge in self.edges {
            let (target, i) = edge.target;
            let b = *map.get(&target).context("缺少粘贴目标")?;
            ensure!(g["nodes"][b]["inputs"][i]["link"].is_null(), "粘贴输入重复");
            wire(g, edge.source, (Some(b), i))?;
            exchange::presentation(g, &V::Null, &edge.link)?;
            let mut path = edge.prefix;
            for id in edge.suffix {
                path.push(*ids.get(&id).context("丢失分线点")?);
            }
            routes.paths.push(path);
        }
        if !routes.points.is_empty() {
            routes.write(g)?;
        }
        // 旧文件可能已有缺失的输出反向索引。只在临时副本交叉核对，
        // 不将修复写入画布。原图健康时任何新增的不一致都必须报错。
        if let Err(err) = verify_links(g) {
            if verify_links(original).is_ok() {
                return Err(err);
            }
            let (_, before) = repair_outputs(original)?;
            let (_, after) = repair_outputs(g)?;
            ensure!(before == after, "粘贴改变了原有索引错误");
        }
        Ok(())
    }
}

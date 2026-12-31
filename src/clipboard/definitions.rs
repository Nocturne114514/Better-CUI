//! 复制子图时只带走所选实例可达的定义。每次粘贴创建独立定义，同一片段里的
//! 多个实例仍共享同一个副本。内部节点、边、组和分线点都要避开目标文档的编号。
use super::*;

fn visit(
    g: &V,
    defs: &HashMap<&str, &V>,
    stack: &mut HashSet<String>,
    seen: &mut HashSet<String>,
    out: &mut Vec<V>,
) -> Result<()> {
    ensure!(stack.len() <= 24, "子图嵌套过深");
    for n in list(&g["nodes"]) {
        let name = text(&n["type"]);
        let Some(def) = defs.get(name) else { continue };
        ensure!(!stack.contains(name), "子图循环引用");
        if !seen.insert(name.to_string()) {
            continue;
        }
        stack.insert(name.to_string());
        visit(def, defs, stack, seen, out)?;
        stack.remove(name);
        out.push((*def).clone());
    }
    Ok(())
}

pub(super) fn reachable(fragment: &V, defs: &[V]) -> Result<V> {
    let mut index = HashMap::new();
    for def in defs {
        let id = def["id"].as_str().context("子图缺少 ID")?;
        ensure!(
            !id.is_empty() && index.insert(id, def).is_none(),
            "子图编号重复或为空"
        );
    }
    let mut out = vec![];
    visit(
        fragment,
        &index,
        &mut HashSet::new(),
        &mut HashSet::new(),
        &mut out,
    )?;
    Ok(V::Array(out))
}

/// 按 UUID 建立完整映射后再改引用，避免父图引用尚未导入的子图。
pub(super) fn detach(fragment: &mut V) -> Result<Vec<V>> {
    ensure!(
        fragment["subgraphs"].is_null() || fragment["subgraphs"].is_array(),
        "无效子图列表"
    );
    let mut defs = reachable(fragment, list(&fragment["subgraphs"]))?;
    if list(&defs).is_empty() {
        return Ok(vec![]);
    }
    // 把非根定义也交给常规工作流解析器检查，尤其是内部节点 ID 和端口类型。
    let mut doc = json!({"nodes":[],"definitions":{"subgraphs":[]}});
    doc["definitions"]["subgraphs"] = defs.take();
    let checked = parse(&doc.to_string())?;
    let mut defs = subgraphs(&checked).to_vec();
    let mut names = HashMap::new();
    for d in &mut defs {
        let id = uuid::Uuid::new_v4().to_string();
        names.insert(key(&d["id"]), id.clone());
        d["id"] = json!(id);
    }
    for g in std::iter::once(fragment).chain(&mut defs) {
        for n in g["nodes"].as_array_mut().context("缺少节点表")? {
            if let Some(new) = names.get(text(&n["type"])) {
                n["type"] = json!(new);
            }
        }
    }
    Ok(defs)
}

#[derive(Default)]
struct Counters {
    node: u64,
    link: u64,
    group: u64,
    point: u64,
}
impl Counters {
    fn read(doc: &V) -> Self {
        let mut c = Self::default();
        for g in std::iter::once(doc).chain(subgraphs(doc)) {
            let high = |field: &str| g["state"][field].as_u64().unwrap_or_default();
            c.node = c
                .node
                .max(high("lastNodeId"))
                .max(g["last_node_id"].as_u64().unwrap_or_default());
            c.link = c
                .link
                .max(high("lastLinkId"))
                .max(g["last_link_id"].as_u64().unwrap_or_default());
            c.group = c.group.max(high("lastGroupId"));
            c.point = c.point.max(high("lastRerouteId"));
            for n in list(&g["nodes"]) {
                c.node = c.node.max(key(&n["id"]).parse().unwrap_or(0));
            }
            for l in list(&g["links"]).iter().chain(list(&g["floatingLinks"])) {
                c.link = c.link.max(key(slot(l, 0)).parse().unwrap_or(0));
            }
            for b in list(&g["groups"]) {
                c.group = c.group.max(b["id"].as_u64().unwrap_or_default());
            }
            c.point = c.point.max(
                crate::routes::point_ids(g)
                    .into_iter()
                    .max()
                    .unwrap_or_default(),
            );
        }
        c
    }
    fn mark(&self, g: &mut V) {
        if g["state"].is_object() || num(&g["version"]) >= 1. {
            g["state"]["lastNodeId"] = json!(self.node);
            g["state"]["lastLinkId"] = json!(self.link);
            g["state"]["lastGroupId"] = json!(self.group);
            g["state"]["lastRerouteId"] = json!(self.point);
        } else {
            g["last_node_id"] = json!(self.node);
            g["last_link_id"] = json!(self.link);
        }
    }
}
pub(super) fn reserve(doc: &mut V, sub: Option<usize>) {
    Counters::read(doc).mark(graph_mut(doc, sub));
}
fn next(n: &mut u64) -> Result<u64> {
    *n = n.checked_add(1).context("子图编号耗尽")?;
    ensure!(*n < (1 << 53), "子图编号超出浏览器范围");
    Ok(*n)
}
type Mapping = HashMap<String, u64>;
fn patch(value: &mut V, ids: &Mapping) {
    if let Some(new) = ids.get(&key(value)) {
        *value = json!(new);
    }
}
fn array<'a>(v: &'a mut V, k: &str) -> impl Iterator<Item = &'a mut V> {
    v.get_mut(k).and_then(V::as_array_mut).into_iter().flatten()
}

/// 节点 ID 还出现在子图提升控件和父实例的预览入口。边界 -10/-20 保留，
/// 不能把端口 UUID、widget 名称或用户文本当成节点引用进行替换。
fn renumber(g: &mut V, c: &mut Counters) -> Result<Mapping> {
    let (fixed, _) = repair_outputs(g)?;
    *g = fixed;
    let mut routes = crate::routes::Routes::read(g)?;
    let mut nodes = Mapping::new();
    let mut links = Mapping::new();
    let mut points = HashMap::new();
    for n in array(g, "nodes") {
        let id = next(&mut c.node)?;
        nodes.insert(key(&n["id"]), id);
        n["id"] = json!(id);
    }
    for edge in array(g, "links").chain(routes.floating.iter_mut().map(|f| &mut f.link)) {
        let id = next(&mut c.link)?;
        ensure!(
            links.insert(key(slot(edge, 0)), id).is_none(),
            "子图连线编号重复"
        );
        set_slot(edge, 0, json!(id));
        for end in [1, 3] {
            if let Some(new) = nodes.get(&key(slot(edge, end))) {
                set_slot(edge, end, json!(new));
            }
        }
    }
    for n in array(g, "nodes") {
        for p in array(n, "inputs") {
            if let Some(l) = p.get_mut("link") {
                patch(l, &links)
            }
        }
        for p in array(n, "outputs") {
            for l in array(p, "links") {
                patch(l, &links)
            }
        }
    }
    for name in ["inputs", "outputs"] {
        for p in array(g, name) {
            for l in array(p, "linkIds") {
                patch(l, &links)
            }
        }
    }
    for w in array(g, "widgets") {
        if let Some(id) = w.get_mut("id") {
            patch(id, &nodes)
        }
    }
    for b in array(g, "groups") {
        ensure!(b.is_object(), "无效分组");
        b["id"] = json!(next(&mut c.group)?);
    }
    if let Some(extra) = g.get_mut("extra") {
        // 旧格式的表按边 ID 做键，需整表重建，原地改名可能覆盖后面尚未搬迁的边。
        if let Some(table) = extra.get_mut("linkPresentation").and_then(V::as_object_mut) {
            for (old, data) in std::mem::take(table) {
                if let Some(new) = links.get(&old) {
                    table.insert(new.to_string(), data);
                }
            }
        }
        for e in array(extra, "linkExtensions") {
            if let Some(id) = e.get_mut("id") {
                patch(id, &links)
            }
        }
    }
    for p in &mut routes.points {
        let id = next(&mut c.point)?;
        points.insert(p["id"].as_u64().context("无效路径")?, id);
        p["id"] = json!(id);
    }
    for path in routes
        .paths
        .iter_mut()
        .chain(routes.floating.iter_mut().map(|f| &mut f.path))
    {
        for v in path {
            *v = *points.get(v).context("缺少分线点")?;
        }
    }
    if crate::routes::present(g) {
        routes.write(g)?;
    }
    c.mark(g);
    verify_links(g)?;
    Ok(nodes)
}

pub(super) fn install(doc: &mut V, mut defs: Vec<V>) -> Result<()> {
    if defs.is_empty() {
        return Ok(());
    }
    let mut counters = Counters::read(doc);
    let mut maps = HashMap::new();
    for def in &mut defs {
        maps.insert(key(&def["id"]), renumber(def, &mut counters)?);
    }
    ensure!(
        doc["definitions"].is_null() || doc["definitions"].is_object(),
        "目标定义无效"
    );
    if doc["definitions"]["subgraphs"].is_null() {
        doc["definitions"]["subgraphs"] = json!([]);
    }
    doc["definitions"]["subgraphs"]
        .as_array_mut()
        .context("目标子图表无效")?
        .extend(defs);
    for sub in std::iter::once(None).chain((0..subgraphs(doc).len()).map(Some)) {
        let g = graph_mut(doc, sub);
        for n in array(g, "nodes") {
            let Some(ids) = maps.get(text(&n["type"])) else {
                continue;
            };
            if let Some(props) = n.get_mut("properties") {
                for w in array(props, "proxyWidgets") {
                    if let Some(id) = ids.get(&key(&w[0])) {
                        w[0] = json!(id.to_string());
                    }
                }
                for e in array(props, "previewExposures") {
                    if let Some(id) = ids.get(&key(&e["sourceNodeId"])) {
                        e["sourceNodeId"] = json!(id.to_string());
                    }
                }
            }
        }
        if sub.is_none() || maps.contains_key(text(&g["id"])) {
            counters.mark(g);
        }
    }
    Ok(())
}

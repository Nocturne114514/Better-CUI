//! 子图的结构编辑。所有写入发生在候选文档上，通过全部检查再由 App 一次提交。
//! 连线用稳定 ID 查找端点，不能沿用删除节点前的数组下标。图内 ID 只在本层有效。
pub mod bindings;
pub mod port_editor;
pub mod ports;
pub mod proxy;
pub mod repair;
use crate::{canvas, graph::*, prompt, routes::transfer::Routing};
use anyhow::{Context, Result, ensure};
use serde_json::{Value as V, json};
use std::collections::{HashMap, HashSet};
use uuid::Uuid;

/// 前端的根图与子图共享节点和连线计数器。尤其是展开后，必须分配全新 ID，
/// 否则旧任务的预览可能挂在已更换的节点上。导入旧工作流时同时扫描实际编号。
fn sync_counters(doc: &mut V) {
    let mut nodes = 0;
    let mut links = 0;
    for g in std::iter::once(&*doc).chain(subgraphs(doc)) {
        let state = &g["state"];
        for id in [&g["last_node_id"], &state["lastNodeId"]]
            .into_iter()
            .chain(list(&g["nodes"]).iter().map(|n| &n["id"]))
        {
            nodes = nodes.max(id.as_u64().unwrap_or(0));
        }
        for id in [&g["last_link_id"], &state["lastLinkId"]]
            .into_iter()
            .chain(
                list(&g["links"])
                    .iter()
                    .chain(list(&g["floatingLinks"]))
                    .map(|l| slot(l, 0)),
            )
        {
            links = links.max(id.as_u64().unwrap_or(0));
        }
    }
    for scope in std::iter::once(None).chain((0..subgraphs(doc).len()).map(Some)) {
        let g = graph_mut(doc, scope);
        if num(&g["version"]) >= 1. || g["state"].is_object() {
            g["state"]["lastNodeId"] = json!(nodes);
            g["state"]["lastLinkId"] = json!(links);
        } else {
            g["last_node_id"] = json!(nodes);
            g["last_link_id"] = json!(links);
        }
    }
}

/// i=1 查上游，i=3 查下游。父图本身也可能是子图。
fn endpoint(g: &V, l: &V, i: usize) -> Result<Endpoint> {
    let id = slot(l, i);
    ensure!(!id.is_null(), "缺失节点编号");
    let node = if id == &g[if i == 1 { "inputNode" } else { "outputNode" }]["id"] {
        None
    } else {
        Some(
            list(&g["nodes"])
                .iter()
                .position(|n| n["id"] == *id)
                .context("连线指向不存在的节点")?,
        )
    };
    Ok((node, port(l, i + 1)?))
}

fn extent(nodes: &[V]) -> Result<egui::Rect> {
    let r = nodes
        .iter()
        .fold(egui::Rect::NOTHING, |r, n| r.union(canvas::bounds(n)));
    ensure!(r.is_positive(), "没有可转换的节点");
    Ok(r)
}

/// 边会重新分配编号。几何路径由 Routing 单独迁移，未知附加数据不能静默丢弃。
fn check_edge(g: &V, l: &V) -> Result<()> {
    let simple = l.as_object().is_none_or(|m| {
        m.iter().all(|(k, v)| {
            v.is_null()
                || matches!(
                    k.as_str(),
                    "id" | "origin_id"
                        | "origin_slot"
                        | "target_id"
                        | "target_slot"
                        | "type"
                        | "parentId"
                        | "hidden"
                        | "label"
                )
        })
    });
    let data = presentation::get(g, l);
    ensure!(
        data.is_null()
            || (data.is_object()
                && (data["hidden"].is_null() || data["hidden"].is_boolean())
                && (data["label"].is_null() || data["label"].is_string())
                && (l.is_object()
                    || data.as_object().is_some_and(|m| m
                        .keys()
                        .all(|k| matches!(k.as_str(), "hidden" | "label"))))),
        "连线标签含无法迁移的附加数据"
    );
    let plain = list(&g["extra"]["linkExtensions"])
        .iter()
        .filter(|e| e["id"] == *slot(l, 0))
        .all(|e| {
            e.as_object().is_some_and(|m| {
                m.keys().all(|k| {
                    matches!(k.as_str(), "id" | "parentId")
                        || (matches!(k.as_str(), "hidden" | "label") && e[k] == data[k])
                })
            })
        });
    ensure!(
        simple && list(l).len() <= 6 && plain,
        "连线含无法迁移的附加数据"
    );
    Ok(())
}

/// 打包时外观跟随终点边，避免合并输出的公共前缀覆盖各支路的名称。
/// 展开时按数据流合并。如果两端有不同的名称，不擅自丢弃其中一个。
fn carry_label(target: &mut V, source: &V, link: &V) -> Result<()> {
    let data = presentation::get(source, link);
    let hidden = data["hidden"] == true;
    let label = text(&data["label"]);
    if !hidden && label.is_empty() {
        return Ok(());
    }
    let last = list(&target["links"]).last().context("缺少转换后的边")?;
    let old = text(&presentation::get(target, last)["label"]);
    ensure!(
        label.is_empty() || old.is_empty() || old == label,
        "子图两侧的连线名称不同，请先统一名称"
    );
    let id = slot(last, 0).clone();
    if hidden {
        presentation::update(target, &id, presentation::Change::Hide(true))?;
    }
    if !label.is_empty() {
        presentation::update(target, &id, presentation::Change::Rename(label.into()))?;
    }
    Ok(())
}

fn reset_ports(n: &mut V) {
    for p in n["inputs"].as_array_mut().into_iter().flatten() {
        p["link"] = V::Null;
    }
    for p in n["outputs"].as_array_mut().into_iter().flatten() {
        p["links"] = json!([]);
    }
}

/// 同一输出接多个内部输入时只创建一个接口。相同显示名不等于同一个输出，
/// 因此合并用来源 ID 和 slot，名称另行去重，避免重存后按名解析歧义。
fn expose(child: &mut V, instance: &mut V, side: &str, source: &V) -> Result<usize> {
    let input = side == "inputs";
    let ports = list(&child[side]);
    let i = ports.len();
    let base = source["name"]
        .as_str()
        .filter(|s| !s.is_empty())
        .unwrap_or(if input { "input" } else { "output" });
    let mut name = base.to_owned();
    let mut suffix = 1;
    while ports.iter().any(|p| p["name"] == name) {
        suffix += 1;
        name = format!("{base}_{suffix}");
    }
    let mut p = json!({"name":name,"type":source["type"]});
    let mut def = p.clone();
    def["id"] = json!(Uuid::new_v4().to_string());
    def["pos"] = json!([if input { 51 } else { 24 }, 24 + i * 20]);
    def["linkIds"] = json!([]);
    child[side]
        .as_array_mut()
        .context("无效接口列表")?
        .push(def);
    if input {
        p["link"] = V::Null;
    } else {
        p["links"] = json!([]);
    }
    instance[side]
        .as_array_mut()
        .context("无效端口列表")?
        .push(p);
    Ok(i)
}

/// 控件连线、命名引线和图形分组的语义彼此不同。普通分组只是背景，保持在父图；
/// 命名引线没有显式边，若只移动其中一端，执行时将找不到原来的数据源。
pub fn pack(
    doc: &V,
    sub: Option<usize>,
    selection: &[usize],
    points: &HashSet<u64>,
) -> Result<(V, Vec<usize>)> {
    let g = graph(doc, sub);
    let picked: HashSet<_> = selection.iter().copied().collect();
    let nodes = list(&g["nodes"]);
    ensure!(
        !picked.is_empty() && picked.iter().all(|&i| i < nodes.len()),
        "请先选择节点"
    );
    let mut selected = vec![];
    let mut ids = HashSet::new();
    let mut named = HashMap::new();
    for (i, n) in nodes.iter().enumerate() {
        let inside = picked.contains(&i);
        if matches!(text(&n["type"]), "SetNode" | "GetNode") {
            let old = named.insert(key(&n["widgets_values"][0]), inside);
            ensure!(
                old.is_none_or(|v| v == inside),
                "请一起选择同名的 SetNode 和 GetNode"
            );
        }
        if inside {
            ensure!(n["id"] != -10 && n["id"] != -20, "节点编号与子图边界冲突");
            ids.insert(key(&n["id"]));
            let mut copy = n.clone();
            reset_ports(&mut copy);
            selected.push(copy);
        }
    }
    let bounds = extent(&selected)?;
    let original = Routing::read(g)?;
    let cuts = original.cuts(g, &ids, points)?;
    let mut outer = original.clone();
    let mut inner = original.empty_copy();
    let mut out = doc.clone();
    sync_counters(&mut out);
    let parent = graph_mut(&mut out, sub);
    // 在删除前分配，避免旧文件没有 last_node_id 时复用被选节点的编号。
    let uid = Uuid::new_v4().to_string();
    let name = format!("子图 {}", subgraphs(doc).len() + 1);
    let at = insert(
        parent,
        json!({"type":uid,"title":name,"inputs":[],"outputs":[],"flags":{},"mode":0,
        "properties":{"previewExposures":crate::exposures::defaults(&selected,subgraphs(doc))},"widgets_values":[]}),
    )?;
    let mut instance = parent["nodes"][at].clone();
    let mut child = json!({"id":uid,"name":name,"version":1,"revision":0,"config":{},"widgets":[],
        "state":{"lastNodeId":instance["id"],"lastLinkId":0,"lastGroupId":0,"lastRerouteId":0},
        "inputNode":{"id":-10},"outputNode":{"id":-20},"inputs":[],"outputs":[],
        "nodes":selected,"links":[],"groups":[]});
    let counter = if parent["state"].is_object() {
        &parent["state"]["lastLinkId"]
    } else {
        &parent["last_link_id"]
    };
    child["state"]["lastLinkId"] = counter.clone();
    let mut incoming = HashMap::new();
    let mut outgoing = HashMap::new();
    let mut crossing = vec![];
    for (edge, l) in list(&g["links"]).iter().enumerate() {
        let a = ids.contains(&key(slot(l, 1)));
        let b = ids.contains(&key(slot(l, 3)));
        if !a && !b {
            continue;
        }
        check_edge(g, l)?;
        let (head, tail) = original.path(l).split_at(cuts[edge]);
        // 边界之前的路径必须相同，才可合并成一条线。
        let src = (key(slot(l, 1)), port(l, 2)?, head.last().copied());
        match (a, b) {
            (true, true) => {
                let from = endpoint(&child, l, 1)?;
                let to = endpoint(&child, l, 3)?;
                wire(&mut child, from, to)?;
                carry_label(&mut child, g, l)?;
                inner.track(&child, head)?;
            }
            (false, true) => {
                let to = endpoint(&child, l, 3)?;
                let k = if let Some(k) = incoming.get(&src) {
                    *k
                } else {
                    let p = child["nodes"][to.0.context("无效内部输入")?]["inputs"][to.1].clone();
                    let k = expose(&mut child, &mut instance, "inputs", &p)?;
                    incoming.insert(src, k);
                    crossing.push((true, l, k, head));
                    k
                };
                wire(&mut child, (None, k), to)?;
                carry_label(&mut child, g, l)?;
                inner.track(&child, tail)?;
            }
            (true, false) => {
                let from = endpoint(&child, l, 1)?;
                let k = if let Some(k) = outgoing.get(&src) {
                    *k
                } else {
                    let p =
                        child["nodes"][from.0.context("无效内部输出")?]["outputs"][from.1].clone();
                    let k = expose(&mut child, &mut instance, "outputs", &p)?;
                    outgoing.insert(src, k);
                    wire(&mut child, from, (None, k))?;
                    inner.track(&child, head)?;
                    k
                };
                crossing.push((false, l, k, tail));
            }
            _ => unreachable!(),
        }
    }
    let center = bounds.center();
    for (k, x, count) in [
        ("inputNode", bounds.left() - 240., incoming.len()),
        ("outputNode", bounds.right() + 80., outgoing.len()),
    ] {
        let h = 48. + count as f32 * 22.;
        child[k]["bounding"] = json!([x, center.y - h / 2., 160, h]);
    }
    let h = 46. + incoming.len().max(outgoing.len()) as f32 * 22.;
    instance["pos"] = json!([center.x - 110., center.y + 15. - h / 2.]);
    instance["size"] = json!([220, h]);
    if parent["state"].is_object() {
        parent["state"]["lastLinkId"] = child["state"]["lastLinkId"].clone();
    } else {
        parent["last_link_id"] = child["state"]["lastLinkId"].clone();
    }
    parent["nodes"][at] = instance;
    delete(parent, selection);
    let idx = list(&parent["nodes"]).len() - 1;
    parent["nodes"][idx]["order"] = json!(idx);
    for (input, l, k, path) in crossing {
        let endpoint_new = (Some(idx), k);
        if input {
            wire(parent, endpoint(parent, l, 1)?, endpoint_new)?;
        } else {
            wire(parent, endpoint_new, endpoint(parent, l, 3)?)?;
            carry_label(parent, g, l)?;
        }
        outer.track(parent, path)?;
    }
    inner.commit(&mut child)?;
    outer.commit(parent)?;
    ensure!(
        out["definitions"].is_null() || out["definitions"].is_object(),
        "无效子图定义"
    );
    if out["definitions"]["subgraphs"].is_null() {
        out["definitions"]["subgraphs"] = json!([]);
    }
    out["definitions"]["subgraphs"]
        .as_array_mut()
        .context("无效子图列表")?
        .push(child);
    sync_counters(&mut out);
    crate::exposures::packed(&mut out, sub, idx);
    Ok((out, vec![idx]))
}

/// 展开时外层可能直接给出了控件值，例如实例宽度为 384，而模板里仍是 128。
/// 如果离线无法确定插件控件的位置，拒绝转换，避免默默退回模板值。
fn materialize(defs: &[V], n: &mut V, slot: usize, value: V, catalog: &V) -> Result<()> {
    let input = &n["inputs"][slot];
    let name = input["widget"]["name"]
        .as_str()
        .or(input["name"].as_str())
        .context("缺失输入名称")?
        .to_owned();
    let meta = &catalog[text(&n["type"])];
    let fields = prompt::editor_names(defs, n, meta);
    // 显式空值须同时写入具名表。原版会保留这种输入，不能还原为默认值。
    if value.is_null() {
        ensure!(
            n["widgets_values_named"].is_null() || n["widgets_values_named"].is_object(),
            "控件表格式无效"
        );
        n["widgets_values_named"][&name] = V::Null;
    }
    if n["widgets_values"].is_object() {
        n["widgets_values"][&name] = value;
    } else {
        let i = fields
            .iter()
            .position(|k| k == &name)
            .with_context(|| format!("无法定位控件 {name}，请先连接后端"))?;
        let mut values = prompt::effective_values(n, meta, &fields).into_owned();
        *values.get_mut(i).context("无法写回子图控件")? = value;
        n["widgets_values"] = values;
    }
    prompt::sync_fields(n, &fields);
    Ok(())
}

/// 展开一个实例，保留其他实例使用的共享定义。新节点按父图重新编号，
/// 所有内部和跨界边使用同一张映射表。实例旁路随容器移除，保留内部各自的 mode。
pub fn unpack(
    doc: &V,
    sub: Option<usize>,
    selection: &[usize],
    catalog: &V,
) -> Result<(V, Vec<usize>)> {
    // 直接调用展开（例如命令行审计）可能尚未经过应用的加载兼容层。
    let migrated = proxy::migrate(doc, catalog)?;
    let doc = migrated.as_ref();
    let &[idx] = selection else {
        anyhow::bail!("请选择一个子图节点")
    };
    let g = graph(doc, sub);
    let instance = &g["nodes"][idx];
    let def = subgraphs(doc)
        .iter()
        .position(|d| d["id"] == instance["type"])
        .context("选中的节点不是子图")?;
    let child = &subgraphs(doc)[def];
    ensure!(sub != Some(def), "不能展开递归引用");
    ensure!(
        list(&child["widgets"]).is_empty()
            && list(&instance["properties"]["proxyWidgets"]).is_empty(),
        "暂不支持展开带代理控件的子图"
    );
    let nodes = list(&child["nodes"]);
    let r = extent(nodes)?;
    let delta = canvas::bounds(instance).center() - r.center();
    let original = Routing::read(g)?;
    let mut ends = original.instance_ends(&instance["id"])?;
    let mut outer_paths = original.clone();
    let mut inner = Routing::read(child)?;
    outer_paths.import(doc, &mut inner, delta)?;
    for l in list(&g["links"]) {
        if slot(l, 1) == &instance["id"] || slot(l, 3) == &instance["id"] {
            check_edge(g, l)?;
        }
    }
    let mut out = doc.clone();
    sync_counters(&mut out);
    let parent = graph_mut(&mut out, sub);
    delete(parent, selection);
    let mut indices = vec![];
    for n in nodes {
        if matches!(text(&n["type"]), "SetNode" | "GetNode") {
            ensure!(
                !list(&g["nodes"]).iter().any(|p| matches!(
                    text(&p["type"]),
                    "SetNode" | "GetNode"
                ) && p["widgets_values"][0]
                    == n["widgets_values"][0]),
                "父图有同名的命名引线"
            );
        }
        let mut copy = n.clone();
        let [x, y] = pair(&n["pos"]);
        set_pair(&mut copy["pos"], [x + delta.x, y + delta.y]);
        reset_ports(&mut copy);
        let index = insert(parent, copy)?;
        indices.push(index);
    }
    for group in list(&child["groups"]) {
        let mut copy = group.clone();
        let b = &mut copy["bounding"];
        ensure!(list(b).len() >= 4, "无效分组坐标");
        b[0] = json!(num(&b[0]) + delta.x);
        b[1] = json!(num(&b[1]) + delta.y);
        let last = list(&parent["groups"])
            .iter()
            .filter_map(|p| p["id"].as_u64())
            .max()
            .unwrap_or_default()
            .max(parent["state"]["lastGroupId"].as_u64().unwrap_or_default());
        copy["id"] = json!(last.checked_add(1).context("分组编号耗尽")?);
        if parent["state"].is_object() {
            parent["state"]["lastGroupId"] = copy["id"].clone();
        }
        if parent["groups"].is_null() {
            parent["groups"] = json!([]);
        }
        parent["groups"]
            .as_array_mut()
            .context("无效分组列表")?
            .push(copy);
    }
    let mut outputs = HashSet::new();
    for l in list(&child["links"]) {
        check_edge(child, l)?;
        let (a, o) = endpoint(child, l, 1)?;
        let (b, i) = endpoint(child, l, 3)?;
        // 直通边界可能同时具有输入前缀和输出尾段。按数据流方向顺序拼接，
        // 扇出时只复用点编号，不能为每个目标复制一套重叠的点。
        let mut path = Vec::new();
        let mut incoming_label = None;
        let from = if let Some(j) = a {
            (Some(indices[j]), o)
        } else {
            match prompt::boundary_input(child, instance, o) {
                prompt::Boundary::Link(id) => {
                    let outer = list(&g["links"])
                        .iter()
                        .find(|e| *slot(e, 0) == id && slot(e, 3) == &instance["id"])
                        .context("子图输入缺少外部连线")?;
                    incoming_label = Some(outer);
                    path.extend_from_slice(original.path(outer));
                    endpoint(parent, outer, 1)?
                }
                prompt::Boundary::Value(v) => {
                    let dest = b.context("无上游的直通端口不能展开")?;
                    // 没有普通上游时，外部悬空线仍要随真实输入迁移。实例可省略
                    // 未连接的控件插槽，因此沿用编译器的按名查找和位置回退规则。
                    if let Some(slot) = prompt::instance_input(child, instance, o) {
                        ends.bind(false, slot, (Some(indices[dest]), i), inner.path(l))?;
                    }
                    if let Some(value) = v {
                        materialize(
                            subgraphs(doc),
                            &mut parent["nodes"][indices[dest]],
                            i,
                            value,
                            catalog,
                        )?;
                    } else {
                        ensure!(
                            nodes[dest]["inputs"][i]["widget"].is_null(),
                            "外部控件未赋值"
                        );
                    }
                    continue;
                }
            }
        };
        path.extend_from_slice(inner.path(l));
        if let Some(j) = b {
            wire(parent, from, (Some(indices[j]), i))?;
            if let Some(input) = incoming_label {
                carry_label(parent, g, input)?;
            }
            carry_label(parent, child, l)?;
            outer_paths.track(parent, &path)?;
        } else {
            ensure!(outputs.insert(i), "子图输出有多条上游连线");
            // 与正常扇出共享内部前缀，直通时还包含父图的上游路径。
            ends.bind(true, i, from, &path)?;
            for outer in list(&g["links"])
                .iter()
                .filter(|e| slot(e, 1) == &instance["id"] && slot(e, 2).as_u64() == Some(i as u64))
            {
                wire(parent, from, endpoint(parent, outer, 3)?)?;
                if let Some(input) = incoming_label {
                    carry_label(parent, g, input)?;
                }
                carry_label(parent, child, l)?;
                carry_label(parent, g, outer)?;
                let mut full = path.clone();
                full.extend_from_slice(original.path(outer));
                outer_paths.track(parent, &full)?;
            }
        }
    }
    for l in list(&g["links"])
        .iter()
        .filter(|e| slot(e, 1) == &instance["id"])
    {
        ensure!(
            outputs.contains(&port(l, 2)?),
            "外部使用的输出在子图中未连接"
        );
    }
    outer_paths.reanchor(doc, parent, &instance["id"], ends)?;
    outer_paths.import_floating(parent, &mut inner, nodes, &indices)?;
    outer_paths.commit(parent)?;
    crate::exposures::unpacked(&mut out, sub, instance, nodes, &indices);
    // 删除无引用定义后，下标会移动。当前图及面包屑需要由 App 以定义 UUID 重新定位。
    let referenced = std::iter::once(&out).chain(subgraphs(&out)).any(|g| {
        list(&g["nodes"])
            .iter()
            .any(|n| n["type"] == instance["type"])
    });
    if !referenced {
        out["definitions"]["subgraphs"]
            .as_array_mut()
            .unwrap()
            .remove(def);
    }
    sync_counters(&mut out);
    Ok((out, indices))
}

/// 新端口只追加到末尾，保持旧端口序号不变。原版重存可能移除未接线的 widget
/// 插槽，因此不能假定实例 inputs 与定义 inputs 等长，也不能按位置重建整个数组。
fn append_instance(def: &V, n: &mut V, side: &str, mut p: V, default: Option<&V>) -> Result<()> {
    let name = key(&p["name"]);
    ensure!(
        !list(&n[side]).iter().any(|q| q["name"] == name),
        "实例已有同名端口"
    );
    if let Some(value) = default {
        let keys = prompt::instance_names(def, n);
        ensure!(!keys.contains(&name), "已有同名控件");
        if n["widgets_values"].is_null() {
            n["widgets_values"] = json!([]);
        }
        if n["widgets_values_named"].is_null() {
            n["widgets_values_named"] = json!({});
        }
        ensure!(n["widgets_values_named"].is_object(), "控件表格式不支持");
        if n["widgets_values"].is_object() {
            n["widgets_values"][&name] = value.clone();
        } else {
            ensure!(
                keys.len() == list(&n["widgets_values"]).len(),
                "无法确认原有控件顺序"
            );
            prompt::sync_fields(n, &keys);
            n["widgets_values"]
                .as_array_mut()
                .context("控件数组错误")?
                .push(value.clone());
        }
        n["widgets_values_named"][&name] = value.clone();
        p["widget"] = json!({"name":name});
    }
    if n[side].is_null() {
        n[side] = json!([]);
    }
    n[side].as_array_mut().context("实例端口格式错误")?.push(p);
    let rows = list(&n["inputs"]).len().max(list(&n["outputs"]).len());
    let [w, h] = pair(&n["size"]);
    set_pair(
        &mut n["size"],
        [w.max(180.), h.max(36. + 22. * rows as f32)],
    );
    Ok(())
}

/// 结构化控件在画布上始终保留原始 JSON，数组仅在生成 API 时包装。
/// 顶层 __value__ 是后端的字面量标记，不能将同名插件对象无损传给后端。
pub(crate) fn check_widget_value(value: &V) -> Result<()> {
    ensure!(
        value.get("__value__").is_none(),
        "控件对象含有后端保留字段 __value__，已保留原图"
    );
    Ok(())
}

/// 从内部节点拖向边界的加号。输入只能从空闲端口创建，避免悄悄覆盖上游；
/// 输出可以保留图内分支。共享定义的所有实例一起更新，任一实例失败即放弃。
pub fn promote(
    doc: &V,
    sub: usize,
    idx: usize,
    slot: usize,
    input: bool,
    catalog: &V,
) -> Result<V> {
    let side = if input { "inputs" } else { "outputs" };
    let g = &subgraphs(doc)[sub];
    let node = &g["nodes"][idx];
    let source = &node[side][slot];
    ensure!(
        source.is_object() && (!input || source["link"].is_null()),
        "请先断开该输入的原连线"
    );
    let default = if input && source["widget"].is_object() {
        let meta = &catalog[text(&node["type"])];
        let name = text(&source["widget"]["name"]);
        let keys = prompt::editor_names(subgraphs(doc), node, meta);
        let j = keys
            .iter()
            .position(|k| k == name)
            .context("无法确定控件顺序")?;
        let values = prompt::effective_values(node, meta, &keys);
        let value = if values.is_object() {
            &values[name]
        } else {
            &values[j]
        };
        ensure!(!value.is_null(), "控件缺少可提升的默认值");
        check_widget_value(value)?;
        Some(value.clone())
    } else {
        None
    };
    let mut out = doc.clone();
    sync_counters(&mut out);
    let child = graph_mut(&mut out, Some(sub));
    let mut template = json!({"inputs":[],"outputs":[]});
    let k = expose(child, &mut template, side, source)?;
    let endpoint = (Some(idx), slot);
    if input {
        wire(child, (None, k), endpoint)?;
    } else {
        wire(child, endpoint, (None, k))?;
    }
    let b = &mut child[if input { "inputNode" } else { "outputNode" }]["bounding"];
    ensure!(list(b).len() == 4, "无效边界尺寸");
    b[3] = json!(num(&b[3]).max(70. + 22. * (k + 1) as f32));
    for scope in std::iter::once(None).chain((0..subgraphs(doc).len()).map(Some)) {
        let parent = graph_mut(&mut out, scope);
        for n in parent["nodes"].as_array_mut().context("缺少节点列表")? {
            if n["type"] == g["id"] {
                append_instance(g, n, side, template[side][0].clone(), default.as_ref())?;
            }
        }
    }
    sync_counters(&mut out);
    Ok(out)
}

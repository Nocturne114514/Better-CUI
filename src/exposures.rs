//! 子图预览只保存路由。图像、视频帧和原文件始终归叶节点的 Gallery 条目所有。
//! 外层实例用 (sourceNodeId, sourcePreviewName) 引用内层项目，name 仅在本实例内唯一。
use crate::graph::*;
use anyhow::{Context, Result, ensure};
use serde_json::{Value as V, json};
use std::collections::HashSet;

const CANVAS: &str = "$$canvas-image-preview";

fn known(n: &V) -> bool {
    matches!(
        text(&n["type"]),
        "KSampler" | "KSamplerAdvanced" | "PreviewImage" | "SaveImage" | "GLSLShader"
    )
}
fn entries(n: &V) -> &[V] {
    list(&n["properties"]["previewExposures"])
}
fn definition<'a>(defs: &'a [V], node: &V) -> Option<&'a V> {
    defs.iter().find(|d| d["id"] == node["type"])
}
fn find<'a>(host: &'a V, id: &str, widget: &str) -> Option<&'a V> {
    entries(host)
        .iter()
        .find(|e| key(&e["sourceNodeId"]) == id && e["sourcePreviewName"] == widget)
}

/// 顺着具体实例走到叶节点。缺项、重复名、损坏的循环定义都不能回退到
/// 同号节点，否则共享定义的两份输出可能互相串图。路径长度和导航上限一致。
fn resolve(host: &V, entry: &V, defs: &[V]) -> Option<String> {
    let mut node = host;
    let mut item = entry;
    let mut path = String::new();
    let mut visited = HashSet::new();
    for _ in 0..24 {
        let d = definition(defs, node)?;
        if !visited.insert(text(&d["id"])) {
            return None;
        }
        let child = key(&item["sourceNodeId"]);
        if child.is_empty() || child.contains(':') {
            return None;
        }
        let source = item["sourcePreviewName"].as_str()?;
        node = list(&d["nodes"]).iter().find(|n| key(&n["id"]) == child)?;
        if !path.is_empty() {
            path.push(':')
        }
        path.push_str(&child);
        if definition(defs, node).is_none() {
            return (source == CANVAS).then_some(path);
        }
        let mut items = entries(node).iter().filter(|e| e["name"] == source);
        item = items.next()?;
        if items.next().is_some() {
            return None;
        }
    }
    None
}

/// 只在几何快照失效时解析，空画布和平移缩放不需要递归查找。
pub fn paths(host: &V, defs: &[V], id: &str) -> Vec<String> {
    let mut seen = HashSet::new();
    entries(host)
        .iter()
        .filter_map(|item| resolve(host, item, defs))
        .filter(|path| seen.insert(path.clone()))
        .map(|path| format!("{id}:{path}"))
        .collect()
}

pub fn visible_path(doc: &V, path: &str) -> bool {
    if path.is_empty() {
        return false;
    }
    let root = path.split(':').next().unwrap_or_default();
    list(&doc["nodes"]).iter().any(|n| {
        key(&n["id"]) == root
            && (path == root || paths(n, subgraphs(doc), root).iter().any(|id| id == path))
    })
}

fn append(items: &mut Vec<V>, id: String, widget: &str) {
    // 不按数组长度命名。删除中间项后仍需避开已保留的后缀和扩展自定义名称。
    let mut name = widget.to_owned();
    let mut suffix = 0;
    while items.iter().any(|e| e["name"] == name) {
        suffix += 1;
        name = format!("{widget}_{suffix}");
    }
    items.push(json!({"name":name,"sourceNodeId":id,"sourcePreviewName":widget}));
}

/// 转换时自动加入与原版一致的五类图像预览，已有嵌套预览保留其内部名称。
/// 普通打开则严格尊重保存的选择，尤其不能把显式空数组恢复成全选。
pub fn defaults(nodes: &[V], defs: &[V]) -> V {
    let mut items = vec![];
    for n in nodes {
        if known(n) {
            append(&mut items, key(&n["id"]), CANVAS)
        } else if definition(defs, n).is_some() {
            for entry in entries(n) {
                if let Some(name) = entry["name"].as_str()
                    && resolve(n, entry, defs).is_some()
                {
                    append(&mut items, key(&n["id"]), name);
                }
            }
        }
    }
    V::Array(items)
}

/// 仅识别旧版再次打包一层后留下的直连引用。修复会公开内层预览，
/// 该内层节点属于共享定义，因此必须由用户显式点击，打开和绘制绝不写入。
#[derive(Debug, PartialEq)]
pub struct Repair {
    def: usize,
    inner: usize,
    slot: usize,
    pub path: String,
}

pub fn repairs(host: &V, defs: &[V]) -> Vec<Repair> {
    let mut result = Vec::new();
    let mut matches = defs
        .iter()
        .enumerate()
        .filter(|(_, d)| d["id"] == host["type"]);
    let Some((def, parent)) = matches.next() else {
        return result;
    };
    if matches.next().is_some() {
        return result;
    }
    let nodes = list(&parent["nodes"]);
    for (slot, item) in entries(host).iter().enumerate() {
        let id = text(&item["sourceNodeId"]);
        if id.is_empty()
            || id.contains(':')
            || item["sourcePreviewName"] != CANVAS
            || text(&item["name"]).is_empty()
            || entries(host)
                .iter()
                .filter(|e| {
                    e["name"] == item["name"]
                        || (e["sourceNodeId"] == id && e["sourcePreviewName"] == CANVAS)
                })
                .count()
                != 1
            || nodes.iter().any(|n| key(&n["id"]) == id)
        {
            continue;
        }
        // 先按编号统计所有可能来源，再检查类型和开关。两实例即使只有
        // 一个开启了预览，也不能证明原引用属于它。
        let mut hits = nodes.iter().enumerate().flat_map(|(i, n)| {
            defs.iter()
                .filter(move |d| d["id"] == n["type"])
                .flat_map(|d| list(&d["nodes"]))
                .filter(move |leaf| key(&leaf["id"]) == id)
                .map(move |leaf| (i, n, leaf))
        });
        let Some((inner, n, leaf)) = hits.next() else {
            continue;
        };
        let child = key(&n["id"]);
        let raw = &n["properties"]["previewExposures"];
        if hits.next().is_some()
            || !known(leaf)
            || definition(defs, leaf).is_some()
            || n["id"].is_null()
            || child.is_empty()
            || child.contains(':')
            || n["type"] == host["type"]
            || nodes.iter().filter(|x| key(&x["id"]) == child).count() != 1
            || defs.iter().filter(|d| d["id"] == n["type"]).count() != 1
            || !raw.is_array()
            || entries(n).iter().any(|e| text(&e["name"]).is_empty())
        {
            continue;
        }
        // 多个失效来源共享内层节点时，在每次修复后重新计算可用公开名。
        let mut proposed = entries(n).to_vec();
        if find(n, id, CANVAS).is_none() {
            append(&mut proposed, id.into(), CANVAS);
        }
        let candidate = proposed
            .iter()
            .find(|e| e["sourceNodeId"] == id && e["sourcePreviewName"] == CANVAS)
            .unwrap();
        let name = text(&candidate["name"]);
        if !name.is_empty()
            && proposed.iter().filter(|e| e["name"] == name).count() == 1
            && find(host, &child, name).is_none()
        {
            result.push(Repair {
                def,
                inner,
                slot,
                path: format!("{child}:{id}"),
            });
        }
    }
    result
}

/// 在副本上同时补齐两级来源。校验最终路径后才交给调用方写入一次撤销记录。
pub fn repair(doc: &V, scope: Option<usize>, index: usize, plan: &Repair) -> Result<V> {
    let host = &graph(doc, scope)["nodes"][index];
    ensure!(
        repairs(host, subgraphs(doc)).contains(plan),
        "预览来源已变化"
    );
    let mut updated = doc.clone();
    let inner = &mut graph_mut(&mut updated, Some(plan.def))["nodes"][plan.inner];
    let id = text(&entries(host)[plan.slot]["sourceNodeId"]);
    if find(inner, id, CANVAS).is_none() {
        let mut items = entries(inner).to_vec();
        append(&mut items, id.into(), CANVAS);
        inner["properties"]["previewExposures"] = V::Array(items);
    }
    let name = find(inner, id, CANVAS).context("无法公开内层预览")?["name"].clone();
    let child = key(&inner["id"]);
    let item = &mut graph_mut(&mut updated, scope)["nodes"][index]["properties"]["previewExposures"]
        [plan.slot];
    item["sourceNodeId"] = json!(child);
    item["sourcePreviewName"] = name;
    let host = &graph(&updated, scope)["nodes"][index];
    ensure!(
        resolve(host, &entries(host)[plan.slot], subgraphs(&updated)).as_ref() == Some(&plan.path),
        "修复后的预览路径不唯一"
    );
    Ok(updated)
}

pub struct Choice {
    pub id: String,
    pub widget: String,
    pub label: String,
    pub enabled: bool,
}

/// 控件按来源标识，切换某项不能影响列表里其他同名节点或未知插件字段。
pub fn choices(host: &V, defs: &[V]) -> Vec<Choice> {
    let Some(d) = definition(defs, host) else {
        return vec![];
    };
    let mut options = vec![];
    for n in list(&d["nodes"]) {
        let id = key(&n["id"]);
        let mut add = |widget: &str, label: String| {
            options.push(Choice {
                id: id.clone(),
                widget: widget.into(),
                label,
                enabled: find(host, &id, widget).is_some(),
            })
        };
        if known(n) || find(host, &id, CANVAS).is_some() && definition(defs, n).is_none() {
            add(CANVAS, format!("#{id}  {}", title(n, &V::Null)));
        } else {
            for e in entries(n) {
                if let Some(path) = resolve(n, e, defs)
                    && let Some(name) = e["name"].as_str()
                {
                    add(
                        name,
                        format!(
                            "#{id}:{path}  {}",
                            instance_title(n, defs).unwrap_or_else(|| title(n, &V::Null))
                        ),
                    );
                }
            }
        }
    }
    options
}

pub fn toggle(doc: &V, scope: Option<usize>, index: usize, option: &Choice) -> Result<V> {
    let mut host = graph(doc, scope)["nodes"][index].clone();
    let props = &host["properties"];
    ensure!(props.is_null() || props.is_object(), "实例属性格式无效");
    let raw = &props["previewExposures"];
    ensure!(raw.is_null() || raw.is_array(), "预览来源格式无效");
    let mut items = entries(&host).to_vec();
    if let Some(e) = find(&host, &option.id, &option.widget) {
        if let Some(sub) = scope {
            let class = &subgraphs(doc)[sub]["id"];
            let used = std::iter::once(doc)
                .chain(subgraphs(doc))
                .flat_map(|g| list(&g["nodes"]))
                .any(|n| {
                    n["type"] == *class && find(n, &key(&host["id"]), text(&e["name"])).is_some()
                });
            ensure!(!used, "请先从外层实例取消此预览");
        }
        let i = items.iter().position(|v| v == e).context("预览已更改")?;
        items.remove(i);
    } else {
        append(&mut items, option.id.clone(), &option.widget);
    }
    host["properties"]["previewExposures"] = V::Array(items);
    Ok(host)
}

/// 在共享定义里继续打包或展开时，所有引用这个定义的实例都要重定位来源。
/// 只改来源二元组，保留对更外层公开的 name 和其余扩展字段。
fn patch(doc: &mut V, sub: Option<usize>, mut remap: impl FnMut(&V) -> Option<(String, String)>) {
    let Some(i) = sub else { return };
    let class = subgraphs(doc)[i]["id"].clone();
    for scope in std::iter::once(None).chain((0..subgraphs(doc).len()).map(Some)) {
        let g = graph_mut(doc, scope);
        for n in g["nodes"]
            .as_array_mut()
            .into_iter()
            .flatten()
            .filter(|n| n["type"] == class)
        {
            if let Some(items) = n
                .get_mut("properties")
                .and_then(|p| p.get_mut("previewExposures"))
                .and_then(V::as_array_mut)
            {
                for item in items {
                    if let Some((id, widget)) = remap(item) {
                        item["sourceNodeId"] = json!(id);
                        item["sourcePreviewName"] = json!(widget);
                    }
                }
            }
        }
    }
}
pub fn packed(doc: &mut V, sub: Option<usize>, idx: usize) {
    if sub.is_none() {
        return;
    }
    let host = &graph(doc, sub)["nodes"][idx];
    let id = key(&host["id"]);
    let items = entries(host).to_vec();
    patch(doc, sub, |old| {
        let item = items.iter().find(|e| {
            key(&e["sourceNodeId"]) == key(&old["sourceNodeId"])
                && e["sourcePreviewName"] == old["sourcePreviewName"]
        })?;
        Some((id.clone(), item["name"].as_str()?.to_owned()))
    });
}
pub fn unpacked(doc: &mut V, sub: Option<usize>, host: &V, old_nodes: &[V], indices: &[usize]) {
    if sub.is_none() {
        return;
    }
    let new_ids: Vec<_> = indices
        .iter()
        .map(|&i| key(&graph(doc, sub)["nodes"][i]["id"]))
        .collect();
    patch(doc, sub, |outer| {
        if key(&outer["sourceNodeId"]) != key(&host["id"]) {
            return None;
        }
        let e = entries(host)
            .iter()
            .find(|v| v["name"] == outer["sourcePreviewName"])?;
        let j = old_nodes
            .iter()
            .position(|n| key(&n["id"]) == key(&e["sourceNodeId"]))?;
        Some((
            new_ids.get(j)?.clone(),
            e["sourcePreviewName"].as_str()?.to_owned(),
        ))
    });
}

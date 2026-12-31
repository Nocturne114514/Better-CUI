//! 子图接口的事务式编辑。内部边界、外层实例和提升控件是三套不同的序号。
//! 先按定义的协议名计算新顺序，再分别映射每个实例，不能把定义下标直接套到实例。
use crate::{graph::*, prompt};
use anyhow::{Context, Result, ensure};
use serde_json::{Value as V, json};
use std::collections::{HashMap, HashSet};

#[derive(Clone, Debug)]
pub enum Change {
    Label(String),
    Move(usize),
    Disconnect,
    Remove,
}

pub fn side(input: bool) -> &'static str {
    if input { "inputs" } else { "outputs" }
}
pub fn display(port: &V) -> &str {
    port["label"]
        .as_str()
        .filter(|s| !s.is_empty())
        .unwrap_or(text(&port["name"]))
}

fn label(port: &mut V, s: &str) {
    if s.trim().is_empty() {
        if let Some(map) = port.as_object_mut() {
            map.shift_remove("label");
        }
    } else {
        port["label"] = json!(s.trim());
    }
}

/// 删除端口允许清理结构完整的几何分线点，但仍保护未知的额外连线数据。
fn check_removal(g: &V, l: &V) -> Result<()> {
    if crate::routes::present(g) {
        crate::routes::Routes::read(g)?;
    }
    super::check_edge(g, l)
}

/// 只更新被编辑端的 slot，保留连线 ID、类型、另一端和附加字段。
/// 删除时同时清掉节点和边界上的反向引用。未支持的分线元数据不能静默丢弃。
fn remap(g: &mut V, id: &V, origin: bool, order: &[usize]) -> Result<()> {
    let (at, field) = if origin {
        (1, "origin_slot")
    } else {
        (3, "target_slot")
    };
    let mut remove = vec![];
    crate::routes::floating::remap_slots(g, id, origin, |old| {
        order.iter().position(|&i| i == old)
    })?;
    let node_id = key(id);
    for l in g
        .get_mut("links")
        .and_then(V::as_array_mut)
        .into_iter()
        .flatten()
    {
        if key(slot(l, at)) != node_id {
            continue;
        }
        let old = port(l, at + 1)?;
        if let Some(new) = order.iter().position(|&x| x == old) {
            if new != old {
                if l.is_object() {
                    l[field] = json!(new);
                } else {
                    l[at + 1] = json!(new);
                }
            }
        } else {
            remove.push(slot(l, 0).clone());
        }
    }
    for link in remove {
        let l = list(&g["links"])
            .iter()
            .find(|l| slot(l, 0) == &link)
            .context("找不到要移除的连线")?;
        check_removal(g, l)?;
        disconnect(g, &link);
    }
    Ok(())
}

/// 端口自带的 UUID、标签和类型随端口移动。pos 是行的布局，仍由原行提供。
fn reorder(ports: &mut V, order: &[usize], boundary: bool) {
    let old = list(ports);
    let new: Vec<_> = order
        .iter()
        .enumerate()
        .map(|(i, &j)| {
            let mut p = old[j].clone();
            if p["slot_index"].is_number() {
                p["slot_index"] = json!(i);
            }
            if boundary && old[i]["pos"].is_array() && p["pos"].is_array() {
                p["pos"] = old[i]["pos"].clone();
            }
            p
        })
        .collect();
    *ports = V::Array(new);
}

/// 将现存键投影到新的定义顺序。界面扩展额外保存的键保持相对位置，
/// 即使浏览器省略了未连线的 input，也能按 widgets_values_named 找回参数。
fn key_order(keys: &[String], rank: &HashMap<String, usize>, removed: Option<&str>) -> Vec<usize> {
    let mut order: Vec<_> = (0..keys.len())
        .filter(|&i| Some(keys[i].as_str()) != removed)
        .collect();
    let indexes: Vec<_> = order
        .iter()
        .enumerate()
        .filter_map(|(j, &i)| rank.contains_key(&keys[i]).then_some(j))
        .collect();
    let mut sorted: Vec<_> = indexes.iter().map(|&j| order[j]).collect();
    sorted.sort_by_key(|&i| rank[&keys[i]]);
    for (i, old) in indexes.into_iter().zip(sorted) {
        order[i] = old;
    }
    order
}

fn widgets(def: &V, n: &mut V, rank: &HashMap<String, usize>, removed: Option<&str>) -> Result<()> {
    let mut widget_rank = HashMap::new();
    let mut drop_key = removed;
    for (name, &i) in rank {
        let alias = list(&n["inputs"])
            .iter()
            .find(|p| p["name"] == *name)
            .and_then(|p| p["widget"]["name"].as_str())
            .unwrap_or(name);
        ensure!(
            widget_rank.insert(alias.to_owned(), i).is_none(),
            "实例控件重名，无法重排"
        );
    }
    if let Some(p) = list(&n["inputs"])
        .iter()
        .find(|p| p["name"].as_str() == removed)
        && let Some(alias) = p["widget"]["name"].as_str()
    {
        drop_key = Some(alias);
    }
    let deleted = drop_key.map(str::to_owned);
    let deleted = deleted.as_deref();
    let values = list(&n["widgets_values"]);
    if !values.is_empty() {
        let keys = prompt::instance_names(def, n);
        ensure!(
            keys.len() == values.len(),
            "实例缺少控件名称，无法确认参数顺序"
        );
        let order = key_order(&keys, &widget_rank, deleted);
        n["widgets_values"] = V::Array(order.into_iter().map(|j| values[j].clone()).collect());
    }
    for field in ["widgets_values", "widgets_values_named"] {
        if let Some(map) = n[field].as_object() {
            let keys: Vec<_> = map.keys().cloned().collect();
            n[field] = V::Object(
                key_order(&keys, &widget_rank, deleted)
                    .into_iter()
                    .map(|j| (keys[j].clone(), map[&keys[j]].clone()))
                    .collect(),
            );
        }
    }
    Ok(())
}

/// 在候选文档中实施一次操作。断开只影响定义内部，删除会同步每个父实例。
/// 操作前后检查受影响的图，避免旧文档缺少反向引用时把一条线接到错误的参数。
pub fn edit(doc: &V, sub: usize, input: bool, index: usize, change: &Change) -> Result<V> {
    let def = subgraphs(doc).get(sub).context("子图不存在")?;
    let field = side(input);
    let ports = list(&def[field]);
    let target = ports.get(index).context("端口不存在")?;
    let name = text(&target["name"]);
    let mut seen = HashSet::new();
    for p in ports {
        let k = text(&p["name"]);
        ensure!(!k.is_empty() && seen.insert(k), "定义端口名为空或重复");
    }
    let mut order: Vec<_> = (0..ports.len()).collect();
    match change {
        Change::Move(to) => {
            ensure!(*to < ports.len(), "移动目标超出端口范围");
            order.remove(index);
            order.insert(*to, index);
        }
        Change::Remove => {
            order.remove(index);
        }
        _ => {}
    }
    let rank: HashMap<_, _> = order
        .iter()
        .enumerate()
        .map(|(i, &j)| (key(&ports[j]["name"]), i))
        .collect();
    let removed = matches!(change, Change::Remove).then_some(name);
    let mut out = doc.clone();
    let g = graph_mut(&mut out, Some(sub));
    verify_links(g)?;
    match change {
        Change::Label(s) => label(&mut g[field][index], s),
        Change::Disconnect => {
            for id in list(&target["linkIds"]) {
                let l = list(&g["links"])
                    .iter()
                    .find(|l| slot(l, 0) == id)
                    .context("边界缺少连线")?;
                check_removal(g, l)?;
                disconnect(g, id);
            }
            verify_links(g)?;
            return Ok(out);
        }
        _ => {
            let boundary = &def[if input { "inputNode" } else { "outputNode" }]["id"];
            ensure!(!boundary.is_null(), "子图缺少边界编号");
            remap(g, boundary, input, &order)?;
            reorder(&mut g[field], &order, true);
        }
    }
    verify_links(g)?;
    for scope in std::iter::once(None).chain((0..subgraphs(doc).len()).map(Some)) {
        let parent = graph_mut(&mut out, scope);
        let instances: Vec<_> = list(&parent["nodes"])
            .iter()
            .enumerate()
            .filter_map(|(i, n)| (n["type"] == def["id"]).then_some(i))
            .collect();
        if instances.is_empty() {
            continue;
        }
        verify_links(parent).context("实例所在图连线不一致，请先检查并修复连线")?;
        for i in instances {
            let n = &mut parent["nodes"][i];
            let keys: Vec<_> = list(&n[field]).iter().map(|p| key(&p["name"])).collect();
            ensure!(
                keys.iter().all(|k| seen.contains(k.as_str()))
                    && keys.iter().collect::<HashSet<_>>().len() == keys.len(),
                "实例与定义的端口名称不匹配"
            );
            ensure!(input || keys.len() == ports.len(), "实例输出不完整");
            if let Change::Label(s) = change {
                if let Some(j) = keys.iter().position(|k| k == name) {
                    label(&mut n[field][j], s);
                }
                continue;
            }
            if input {
                widgets(def, n, &rank, removed)?;
            }
            let local = key_order(&keys, &rank, removed);
            let id = n["id"].clone();
            if !keys.is_empty() {
                reorder(&mut n[field], &local, false);
            }
            remap(parent, &id, !input, &local)?;
        }
        verify_links(parent)?;
    }
    Ok(out)
}

/// --audit 只处理内存副本。每个端口分别验证删除，每组接口额外验证一次
/// 首尾互移及还原。未安装第三方节点也能检查连线，不能据此判断执行结果。
#[derive(Default)]
pub struct Audit {
    sides: usize,
    moved_back: usize,
    labels: usize,
    removals: usize,
    disconnected: usize,
    total: usize,
}
impl Audit {
    pub fn check(&mut self, doc: &V) {
        for (sub, g) in subgraphs(doc).iter().enumerate() {
            for input in [true, false] {
                let ports = list(&g[side(input)]);
                if ports.len() > 1 {
                    self.sides += 1;
                    let last = ports.len() - 1;
                    let roundtrip = edit(doc, sub, input, 0, &Change::Move(last))
                        .and_then(|d| edit(&d, sub, input, last, &Change::Move(0)));
                    self.moved_back += usize::from(roundtrip.as_ref().is_ok_and(|d| d == doc));
                }
                for (i, _) in ports.iter().enumerate() {
                    self.total += 1;
                    let apply = |c| edit(doc, sub, input, i, &c);
                    self.labels += usize::from(apply(Change::Label("临时显示名".into())).is_ok());
                    self.removals += usize::from(apply(Change::Remove).is_ok());
                    self.disconnected += usize::from(apply(Change::Disconnect).is_ok());
                }
            }
        }
    }
    pub fn report(&self) {
        println!(
            "port_audit total={} labels={} removed={} disconnected={} move_roundtrip={}/{}",
            self.total, self.labels, self.removals, self.disconnected, self.moved_back, self.sides
        );
    }
}

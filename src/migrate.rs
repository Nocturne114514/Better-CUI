//! 按同一后端的 /node_replacements 和 /object_info 迁移旧节点。
//! 仅在用户选择后操作副本。升级过程中不请求模型、不执行图，也不猜测插件别名。
use crate::{autogrow, dynamic, graph::*, prompt, routes};
use anyhow::{Context as _, Result, ensure};
use serde_json::{Value as V, json};
use std::collections::{HashMap, HashSet};

#[derive(Clone, Copy)]
pub struct Candidate<'a> {
    pub scope: Option<usize>,
    pub index: usize,
    /// 后端同一旧类型下的规则序号，区分目标类型相同但参数映射不同的方案。
    pub plan: usize,
    pub rule: &'a V,
}

/// 旧类型仍存在时也允许显式升级。每个定义只列一次，共享实例通过原 ID 引用它。
pub fn candidates<'a>(doc: &V, catalog: &V, rules: &'a V) -> Vec<Candidate<'a>> {
    let mut rows = vec![];
    for scope in std::iter::once(None).chain((0..subgraphs(doc).len()).map(Some)) {
        for (index, node) in list(&graph(doc, scope)["nodes"]).iter().enumerate() {
            let class = text(&node["type"]);
            if class.is_empty() || subgraphs(doc).iter().any(|d| d["id"] == class) {
                continue;
            }
            for (plan, rule) in list(&rules[class]).iter().enumerate() {
                let to = text(&rule["new_node_id"]);
                if rule["old_node_id"] == class
                    && class != to
                    && !to.is_empty()
                    && catalog[to].is_object()
                {
                    rows.push(Candidate {
                        scope,
                        index,
                        plan,
                        rule,
                    });
                }
            }
        }
    }
    rows
}

/// 旧版本的数组里可能没有末尾新加的控件。动态分支关闭时位置会缩短，
/// 这时优先使用匹配的旧目录，不能拿启用分支的完整键序解码。
fn saved(old: &V, meta: &V, rule: &V, defaults: &[String]) -> Result<HashMap<String, V>> {
    let raw = &old["widgets_values"];
    if let Some(m) = raw.as_object() {
        return Ok(m.iter().map(|(k, v)| (k.clone(), v.clone())).collect());
    }
    ensure!(raw.is_null() || raw.is_array(), "无法识别旧控件");
    let values = list(raw);
    let mut names = prompt::names(old, meta);
    let ids = list(&rule["old_widget_ids"]);
    let named = old["widgets_values_named"].as_object();
    let confirmed = named.is_some_and(|m| {
        m.len() == values.len()
            && names.len() == values.len()
            && names.iter().zip(values).all(|(k, v)| m.get(k) == Some(v))
    });
    if !ids.is_empty() && !dynamic::enabled(meta) && !confirmed {
        names = ids.iter().map(|s| text(s).to_owned()).collect();
    } else if names.is_empty() && rule["input_mapping"].is_null() {
        names = defaults.to_vec();
    } else if names.is_empty()
        && values.len() == 1
        && defaults.len() == 1
        && let [m] = list(&rule["input_mapping"])
        && m["new_id"] == defaults[0]
    {
        // T2IAdapterLoader 的旧文件可能既无 widget 端口也无具名表。
        // 单个旧值且只有一对明确的输入映射时，字段名仍是唯一的。
        names.push(text(&m["old_id"]).to_owned());
    }
    ensure!(names.len() >= values.len(), "旧控件缺少字段名");
    let mut out = HashMap::new();
    for (k, v) in names.into_iter().zip(values) {
        ensure!(
            !k.is_empty() && out.insert(k, v.clone()).is_none(),
            "旧控件字段重复或为空"
        );
    }
    Ok(out)
}

fn target<'a>(rule: &'a V, k: &'a str) -> Option<&'a str> {
    if rule["input_mapping"].is_null() {
        return Some(k);
    }
    let mut maps = list(&rule["input_mapping"])
        .iter()
        .filter(|m| m["old_id"] == k);
    let name = maps.next()?["new_id"].as_str()?;
    maps.next().is_none().then_some(name)
}

/// 先用具名值选择动态分支，再按新目录的顺序写回数组。没有旧值时保留
/// 后端给出的 set_value，尤其是新增控件。已有值（包括 false 和 0）优先。
fn widgets(old: &V, node: &mut V, catalog: &V, rule: &V) -> Result<()> {
    let meta = &catalog[text(&node["type"])];
    let defaults = prompt::names(node, meta);
    let source = saved(old, &catalog[text(&old["type"])], rule, &defaults)?;
    let mut data = json!({});
    for m in list(&rule["input_mapping"]) {
        let name = m["new_id"]
            .as_str()
            .filter(|s| !s.is_empty())
            .context("映射缺少目标字段")?;
        if let Some(v) = m.get("set_value") {
            data[name] = v.clone()
        }
    }
    let mut used = HashSet::new();
    for (k, v) in &source {
        let name = target(rule, k).with_context(|| format!("旧控件 {k} 无唯一映射"))?;
        ensure!(used.insert(name), "多个参数写入 {name}");
        data[name] = v.clone();
    }
    if dynamic::enabled(meta) {
        // rebuild 依赖旧键序移除初始分支的空口，随后按新分支重新生成。
        node["widgets_values"] = data.clone();
        dynamic::rebuild(node, meta, &defaults)?;
        let layout = dynamic::layout(node, meta);
        let mut values = vec![];
        for (name, _) in layout {
            values.push(node["widgets_values"][&name].clone());
        }
        node["widgets_values"] = V::Array(values);
    } else {
        for (i, k) in defaults.iter().enumerate() {
            if let Some(v) = data.get(k) {
                ensure!(node["widgets_values"].get(i).is_some(), "新控件布局不完整");
                node["widgets_values"][i] = v.clone();
            }
        }
    }
    let keys = prompt::names(node, meta);
    for k in data.as_object().unwrap().keys().map(String::as_str) {
        // 关闭采样时，TextGenerate 的迁移规则仍声明了仅在 on 分支存在的
        // presence_penalty 初始值。只跳过未启用分支的默认项，不丢旧字段。
        if !used.contains(k)
            && !keys.iter().any(|key| key == k)
            && k.split_once('.')
                .is_some_and(|(parent, _)| prompt::spec(meta, parent)[0] == dynamic::TYPE)
        {
            continue;
        }
        let i = keys
            .iter()
            .position(|name| name == k)
            .with_context(|| format!("新节点没有控件 {k}"))?;
        ensure!(
            prompt::value(&node["widgets_values"], i, k) == data[k],
            "控件 {k} 的值不适用于新版本"
        );
    }
    if old["widgets_values_named"].is_object() {
        node["widgets_values_named"] = old["widgets_values_named"].clone();
        for k in source.keys() {
            if !keys.contains(k) {
                node["widgets_values_named"]
                    .as_object_mut()
                    .unwrap()
                    .remove(k);
            }
        }
        prompt::sync_named(node, meta);
    }
    Ok(())
}

fn output(rule: &V, node: &V, port: &V, i: usize) -> Option<usize> {
    if rule["output_mapping"].is_null() {
        if rule["input_mapping"].is_null() {
            return list(&node["outputs"])
                .iter()
                .position(|p| p["name"] == port["name"]);
        }
        return Some(i);
    }
    // 同一个旧槽声明了多个目标时，取第一项会让接线取决于规则排列。
    // 返回 None 让 rewire 拒绝已接线的歧义槽，空闲槽仍可按新目录重建。
    let mut maps = list(&rule["output_mapping"])
        .iter()
        .filter(|v| v["old_idx"] == i);
    let target = maps.next()?["new_idx"].as_u64()?.try_into().ok()?;
    maps.next().is_none().then_some(target)
}

/// 所有受影响的索引一起移动。端口上的 link(s) 与边表始终保留同一个 ID，
/// 线段的分线点、标签和悬空线不需要删除重建。无法迁移的已用端口拒绝整批变更。
fn rewire(g: &mut V, old: &V, new: &mut V, rule: &V, out: bool) -> Result<()> {
    let (side, refs, k) = if out {
        ("outputs", "links", 1)
    } else {
        ("inputs", "link", 3)
    };
    let mut slots = Vec::new();
    let mut occupied = HashSet::new();
    for (i, p) in list(&old[side]).iter().enumerate() {
        let name = text(&p["name"]);
        let to = if out {
            output(rule, new, p, i)
        } else {
            target(rule, name)
                .and_then(|dest| list(&new[side]).iter().position(|v| v["name"] == dest))
        }
        .filter(|&j| {
            let Some(q) = new[side].get(j) else {
                return false;
            };
            let ty = text(&q["type"]);
            compatible(text(&p["type"]), ty)
        });
        slots.push(to);
        let live = if out {
            !list(&p[refs]).is_empty()
        } else {
            !p[refs].is_null()
        };
        if live {
            let j = to.with_context(|| format!("已连接端口 {name} 无兼容目标"))?;
            ensure!(occupied.insert(j), "多条旧端口映射到同一端口 {name}");
            new[side][j][refs] = p[refs].clone();
        }
        if let Some(j) = to
            && !p["label"].is_null()
        {
            new[side][j]["label"] = p["label"].clone()
        }
    }
    let map = |i: usize| slots.get(i).copied().flatten();
    routes::floating::remap_slots(g, &old["id"], out, map)?;
    for l in g
        .get_mut("links")
        .and_then(V::as_array_mut)
        .into_iter()
        .flatten()
    {
        if slot(l, k) == &old["id"] {
            let j = map(port(l, k + 1)?).context("端点编号无法迁移")?;
            set_slot(l, k + 1, json!(j));
        }
    }
    Ok(())
}

fn one(g: &mut V, idx: usize, rule: &V, catalog: &V) -> Result<()> {
    let old = &g["nodes"][idx];
    let to = text(&rule["new_node_id"]);
    ensure!(
        old["type"] == rule["old_node_id"] && !old["id"].is_null(),
        "节点已变化"
    );
    for k in ["input_mapping", "output_mapping", "old_widget_ids"] {
        ensure!(rule[k].is_null() || rule[k].is_array(), "无效映射 {k}");
    }
    let mut node = prompt::create(to, &catalog[to], pair(&old["pos"]));
    widgets(old, &mut node, catalog, rule)?;
    let mut result = old.clone();
    for k in [
        "type",
        "inputs",
        "outputs",
        "widgets_values",
        "widgets_values_named",
    ] {
        if let Some(v) = node.get(k) {
            result[k] = v.clone()
        }
    }
    ensure!(
        result["properties"].is_null() || result["properties"].is_object(),
        "节点属性格式不符"
    );
    result["properties"]["Node name for S&R"] = json!(to);
    let old = std::mem::take(&mut g["nodes"][idx]);
    rewire(g, &old, &mut result, rule, false)?;
    // 旧缩放节点固定输出 IMAGE，迁移后仍允许改接 MASK。迁移时只继承
    // 已接入的具体类型，不走手工改线时会移除不兼容分支的交互路径。
    if to == "ResizeImageMaskNode"
        && result["outputs"][0]["type"] == "*"
        && let Some(p) = list(&result["inputs"])
            .iter()
            .find(|p| p["name"] == "input" && !p["link"].is_null())
        && let Some(l) = list(&g["links"]).iter().find(|l| slot(l, 0) == &p["link"])
        && matches!(text(slot(l, 5)), "IMAGE" | "MASK")
    {
        result["outputs"][0]["type"] = slot(l, 5).clone();
    }
    rewire(g, &old, &mut result, rule, true)?;
    g["nodes"][idx] = result;
    Ok(())
}

/// 共享子图的代理控件引用节点和参数名。这里拒绝会令现有绑定失效的重命名。
fn check_proxy(doc: &V, c: Candidate<'_>) -> Result<()> {
    let Some(idx) = c.scope else { return Ok(()) };
    let def = &subgraphs(doc)[idx];
    let id = key(&def["nodes"][c.index]["id"]);
    let check = |name: &str| ensure_target(c.rule, name);
    for w in list(&def["widgets"]) {
        if key(&w["id"]) == id {
            check(text(&w["name"]))?;
        }
    }
    for g in std::iter::once(doc).chain(subgraphs(doc)) {
        for n in list(&g["nodes"]).iter().filter(|n| n["type"] == def["id"]) {
            for w in list(&n["properties"]["proxyWidgets"]) {
                if key(&w[0]) == id {
                    check(text(&w[1]))?
                }
            }
        }
    }
    Ok(())
}
fn ensure_target(rule: &V, name: &str) -> Result<()> {
    ensure!(
        target(rule, name) == Some(name),
        "请先解除提升的控件 {name}"
    );
    Ok(())
}

pub fn apply(doc: &V, catalog: &V, rows: &[Candidate<'_>], repair: bool) -> Result<V> {
    ensure!(!rows.is_empty(), "未选择升级项");
    let mut seen = HashSet::new();
    let mut scopes = HashSet::new();
    let mut next = doc.clone();
    for &row in rows {
        ensure!(
            seen.insert((row.scope, row.index)),
            "同一节点有多个升级方案，请单独选择"
        );
        let g = graph_mut(&mut next, row.scope);
        if scopes.insert(row.scope) && verify_links(g).is_err() {
            // 旧文件可能只漏了输出的 links。仅在用户勾选时重建反向索引。
            // repair_outputs 还会核对每条输入和所有边界，不能为损坏的边猜测目标。
            ensure!(repair, "接线索引不一致。可勾选修复输出索引后重试");
            *g = repair_outputs(g)
                .context("无法仅通过修复输出索引恢复接线")?
                .0;
        }
        let id = key(&g["nodes"][row.index]["id"]);
        check_proxy(doc, row)
            .and_then(|()| one(g, row.index, row.rule, catalog))
            .with_context(|| format!("节点 #{id}"))?;
    }
    for scope in scopes {
        let g = graph_mut(&mut next, scope);
        autogrow::after_links(g, graph(doc, scope), catalog);
        verify_links(g)?;
        if routes::present(g) {
            routes::Routes::read(g)?;
        }
    }
    Ok(next)
}

//! 旧版 LiteGraph 把内部控件引用存在实例 properties.proxyWidgets 中。
//! 原版加载时将其提升为普通子图输入。只在副本上做同样的转换，
//! 让执行图、交互编辑和展开共用已有的边界逻辑，不在绘制时逐帧迁移。
use super::*;
use std::borrow::Cow;

fn entries(n: &V) -> &[V] {
    list(&n["properties"]["proxyWidgets"])
}

pub fn pending(doc: &V) -> bool {
    !subgraphs(doc).is_empty()
        && std::iter::once(doc)
            .chain(subgraphs(doc))
            .any(|g| list(&g["nodes"]).iter().any(|n| !entries(n).is_empty()))
}

/// 先尝试原名，确保名称本身带冒号的控件优先。早期嵌套实例曾把
/// 一串节点编号拼到字段名前，只剥掉纯数字前缀，不能匹配任意后缀。
fn widget_slot(g: &mut V, entry: &V, catalog: &V) -> Result<(usize, usize)> {
    ensure!(
        matches!(list(entry).len(), 2 | 3) && (entry[0].is_string() || entry[0].is_number()),
        "代理控件记录无效"
    );
    let id = key(&entry[0]);
    let idx = list(&g["nodes"])
        .iter()
        .position(|n| key(&n["id"]) == id)
        .context("缺少代理控件的来源节点")?;
    let node = &mut g["nodes"][idx];
    let meta = crate::controls::editor_meta(node, catalog);
    let mut field = entry[1].as_str().context("代理控件缺少名称")?;
    loop {
        let mut slots = list(&node["inputs"])
            .iter()
            .enumerate()
            .filter(|(_, p)| p["widget"]["name"] == field);
        if let Some((i, _)) = slots.next() {
            ensure!(slots.next().is_none(), "代理控件名称重复");
            return Ok((idx, i));
        }
        let spec = prompt::spec(meta, field);
        if prompt::widget(spec) {
            // 原版重存会压缩未连线的控件槽。只追加缺失槽，不移动已有边。
            ensure!(
                !list(&node["inputs"]).iter().any(|p| p["name"] == field),
                "代理控件与普通端口重名"
            );
            let ty = if spec[0].is_array() {
                "COMBO"
            } else {
                text(&spec[0])
            };
            if node["inputs"].is_null() {
                node["inputs"] = json!([]);
            }
            let inputs = node["inputs"].as_array_mut().context("内部输入列表无效")?;
            inputs.push(json!({"name":field,"type":ty,"widget":{"name":field},"link":null}));
            return Ok((idx, inputs.len() - 1));
        }
        let Some((_, rest)) = field
            .split_once(':')
            .filter(|(p, _)| p.trim().parse::<u64>().is_ok())
        else {
            anyhow::bail!("缺少代理控件的输入槽，请连接后端后重试")
        };
        field = rest.trim_start();
    }
}

/// 已存在的边界输入允许复用。为普通内部连接另造边界会覆盖真实上游，必须拒绝。
fn expose_widget(g: &mut V, idx: usize, i: usize) -> Result<usize> {
    let source = g["nodes"][idx]["inputs"][i].clone();
    if !source["link"].is_null() {
        let edge = list(&g["links"])
            .iter()
            .find(|l| slot(l, 0) == &source["link"])
            .context("代理控件的连线不存在")?;
        ensure!(
            slot(edge, 1) == &g["inputNode"]["id"]
                && slot(edge, 3) == &g["nodes"][idx]["id"]
                && port(edge, 4)? == i,
            "代理控件已有内部上游"
        );
        return port(edge, 2);
    }
    let mut host = json!({"inputs":[]});
    let k = expose(g, &mut host, "inputs", &source)?;
    wire(g, (None, k), (Some(idx), i))?;
    ensure!(g["inputNode"].is_object(), "子图入口无效");
    let b = &mut g["inputNode"]["bounding"];
    if list(b).len() == 4 {
        b[3] = json!(num(&b[3]).max(70. + 22. * (k + 1) as f32));
    }
    Ok(k)
}

struct Field {
    slot: usize,
    name: String,
    default: V,
}

/// 值的顺序必须与子图定义一致，代理表的顺序仅用于读取每个实例的旧值。
/// 内部模板值只作缺省值，不能让第一个实例修改所有实例的默认设置。
fn fields(g: &V, catalog: &V, explicit: Option<&HashMap<usize, V>>) -> Result<Vec<Field>> {
    let mut result = vec![];
    for (slot_index, b) in list(&g["inputs"]).iter().enumerate() {
        let mut value = None;
        for l in list(&g["links"])
            .iter()
            .filter(|l| slot(l, 1) == &g["inputNode"]["id"] && slot(l, 2) == slot_index)
        {
            let (Some(idx), i) = endpoint(g, l, 3)? else {
                continue;
            };
            let n = &g["nodes"][idx];
            let Some(field) = n["inputs"][i]["widget"]["name"].as_str() else {
                continue;
            };
            // 蓝图根实例的明确值优先于任意内部缺省值。多个目标的缺省值
            // 可能互不相同，只有需要推断缺省值时才要求它们一致。
            if let Some(v) = explicit.and_then(|values| values.get(&slot_index)) {
                value = Some(v.clone());
                break;
            }
            let meta = crate::controls::editor_meta(n, catalog);
            let names = prompt::names(n, meta);
            let j = names
                .iter()
                .position(|k| k == field)
                .context("无法定位代理控件的默认值")?;
            let default = prompt::value(&prompt::effective_values(n, meta, &names), j, field);
            ensure!(
                value.as_ref().is_none_or(|old| *old == default),
                "共享代理控件的默认值不一致"
            );
            value = Some(default);
        }
        if let Some(default) = value {
            let name = b["name"]
                .as_str()
                .filter(|k| !k.is_empty())
                .context("子图入口缺少名称")?
                .to_owned();
            result.push(Field {
                slot: slot_index,
                name,
                default,
            });
        }
    }
    Ok(result)
}

struct Host {
    scope: Option<usize>,
    index: usize,
    // 同一个共享定义可以有多个实例，旧值严格按本实例的代理表索引读取。
    overrides: HashMap<usize, V>,
}

fn materialize_host(n: &mut V, g: &V, old: usize, fields: &[Field], host: Host) -> Result<()> {
    let values = list(&n["widgets_values"]);
    ensure!(
        n["widgets_values"].is_null() || n["widgets_values"].is_array(),
        "旧代理控件需要位置数组"
    );
    let named = &n["widgets_values_named"];
    ensure!(named.is_null() || named.is_object(), "无效代理控件具名表");
    ensure!(
        values.len()
            <= entries(n)
                .len()
                .max(fields.iter().filter(|f| f.slot < old).count()),
        "旧实例存在无法定位的额外控件"
    );
    let mut table = json!({});
    let mut ordered = Vec::new();
    for f in fields {
        let k = &f.name;
        ensure!(table.get(k).is_none(), "重复的子图输入名");
        if let Some(slot) = prompt::instance_input(g, n, f.slot)
            && let Some(alias) = n["inputs"][slot]["widget"]["name"].as_str()
        {
            ensure!(alias == k, "代理控件的实例别名不一致");
        }
        // 浏览器先用已有端口消费位置值，再按旧表逐项覆盖。原版将缺少数组项与
        // 显式 null 分开处理。零、false 和空串也都必须原样传递。
        let fallback = (f.slot < old)
            .then(|| named.get(k).or_else(|| values.get(ordered.len())))
            .flatten();
        let value = host
            .overrides
            .get(&f.slot)
            .or(fallback)
            .unwrap_or(&f.default);
        check_widget_value(value)?;
        if !value.is_null() && !f.default.is_null() {
            ensure!(
                value.is_array() == f.default.is_array()
                    && value.is_object() == f.default.is_object(),
                "代理控件「{k}」与内部控件的结构不一致"
            );
        }
        table[k] = value.clone();
        ordered.push(value.clone());
    }
    ensure!(
        named
            .as_object()
            .is_none_or(|m| m.keys().all(|k| table.get(k).is_some())),
        "旧实例存在无法定位的具名控件"
    );
    for f in fields.iter().filter(|f| f.slot >= old) {
        let p = json!({"name":f.name,"type":g["inputs"][f.slot]["type"],"link":null,"widget":{"name":f.name}});
        append_instance(g, n, "inputs", p, None)?;
    }
    n["widgets_values"] = V::Array(ordered);
    n["widgets_values_named"] = table;
    if let Some(props) = n["properties"].as_object_mut() {
        props.shift_remove("proxyWidgets");
    }
    Ok(())
}

/// 原版将被代理的独立参数留在画布上，并把直接消费者改接到同一入口。
/// 原地改边的起点，保留边 ID、标签、分线点和所有终点的反向引用。
fn primitive_input(g: &mut V, idx: usize, catalog: &V) -> Result<usize> {
    let n = g["nodes"][idx].clone();
    let id = &n["id"];
    let output = &n["outputs"][0];
    ensure!(
        n["mode"].as_i64().unwrap_or_default() == 0
            && list(&n["outputs"]).len() == 1
            && !list(&output["links"]).is_empty()
            && n["properties"]
                .get("proxyBypassedToSubgraphInput")
                .is_none(),
        "代理的独立参数没有可迁移的直接连接"
    );
    ensure!(
        n["widgets_values"].get(1).is_none_or(|v| v == "fixed")
            && n["widgets_values"].get(2).is_none_or(|v| v == "")
            && list(&n["widgets_values"]).len() <= 3,
        "请先把独立参数设为固定值并清除筛选"
    );
    ensure!(
        n["properties"].is_null() || n["properties"].is_object(),
        "独立参数属性无效"
    );
    verify_links(g)?;
    // 同步原参数到每个直接消费者，未覆盖该项的其他实例继承同一默认值。
    crate::primitive::write(g, idx, n.clone(), catalog)?;
    let title = n["title"]
        .as_str()
        .filter(|s| !s.is_empty())
        .unwrap_or("value");
    let source = json!({"name":title,"type":output["type"]});
    let k = expose(g, &mut json!({"inputs":[]}), "inputs", &source)?;
    let boundary = g["inputNode"]["id"].clone();
    ensure!(!boundary.is_null(), "子图入口无效");
    for edge in g["links"].as_array_mut().context("缺少独立参数连线")? {
        if slot(edge, 1) != id {
            continue;
        }
        if edge.is_array() {
            edge[1] = boundary.clone();
            edge[2] = json!(k);
        } else {
            edge["origin_id"] = boundary.clone();
            edge["origin_slot"] = json!(k);
        }
    }
    g["inputs"][k]["linkIds"] = output["links"].clone();
    let name = g["inputs"][k]["name"].clone();
    let node = &mut g["nodes"][idx];
    node["outputs"][0]["links"] = json!([]);
    node["properties"]["proxyBypassedToSubgraphInput"] = name;
    let map = node.as_object_mut().unwrap();
    map.shift_remove("widgets_values");
    map.shift_remove("widgets_values_named");
    let b = &mut g["inputNode"]["bounding"];
    if list(b).len() == 4 {
        b[3] = json!(num(&b[3]).max(70. + 22. * (k + 1) as f32));
    }
    Ok(k)
}

/// 一个定义的所有实例共用已改接的独立参数入口。辅助控件仍占原下标，
/// 只跳过没有独立值的预览或生成策略，禁止把后续控件错移一格。
fn resolve_entries(
    g: &mut V,
    node: &V,
    catalog: &V,
    primitives: &mut HashMap<usize, usize>,
) -> Result<HashMap<usize, V>> {
    let mut overrides = HashMap::new();
    let mut seen = HashSet::new();
    for (j, e) in entries(node).iter().enumerate() {
        ensure!(
            matches!(list(e).len(), 2 | 3) && (e[0].is_number() || e[0].is_string()),
            "代理控件记录无效"
        );
        let field = e[1].as_str().context("代理控件名称缺失")?;
        let id = key(&e[0]);
        let slot = if id == "-1" {
            let mut ports = list(&g["inputs"])
                .iter()
                .enumerate()
                .filter(|(_, p)| p["name"] == field);
            let (i, _) = ports.next().context("代理控件引用不存在的入口")?;
            ensure!(ports.next().is_none(), "子图入口重名");
            i
        } else {
            let idx = list(&g["nodes"])
                .iter()
                .position(|n| key(&n["id"]) == id)
                .context("缺少代理控件的来源节点")?;
            let n = &g["nodes"][idx];
            if matches!(field, "control_after_generate" | "$$canvas-image-preview")
                && !list(&n["inputs"])
                    .iter()
                    .any(|p| p["widget"]["name"] == field)
            {
                ensure!(node["widgets_values"][j].is_null(), "辅助控件带有独立值");
                continue;
            }
            if n["type"] == crate::primitive::CLASS {
                let kind = text(&n["outputs"][0]["type"]);
                ensure!(
                    !field.is_empty()
                        && (field == "value" || n["outputs"][0]["widget"]["name"] == field),
                    "独立参数代理名称不匹配"
                );
                if let Some(v) = node["widgets_values"].get(j) {
                    ensure!(crate::primitive::valid(kind, v), "独立参数代理值类型不匹配");
                }
                if let Some(k) = primitives.get(&idx) {
                    *k
                } else {
                    let k = primitive_input(g, idx, catalog)?;
                    primitives.insert(idx, k);
                    k
                }
            } else {
                let (idx, i) = widget_slot(g, e, catalog)?;
                expose_widget(g, idx, i)?
            }
        };
        ensure!(seen.insert(slot), "代理控件重复指向入口");
        if let Some(v) = node["widgets_values"].get(j) {
            overrides.insert(slot, v.clone());
        }
    }
    Ok(overrides)
}

/// 蓝图根节点只有一个实例，旧表可以同时引用已公开的输入（-1）和内部控件。
/// 局部副本上完成迁移再替换，遇到插件私有记录时留下完整原表，供联网后重试。
pub(crate) fn prepare_blueprint(root: &mut V, node: &mut V) -> Result<()> {
    if entries(node).is_empty() {
        return Ok(());
    }
    ensure!(list(&root["widgets"]).is_empty(), "蓝图含独立控件");
    let mut g = root.clone();
    let old = list(&g["inputs"]).len();
    let overrides = resolve_entries(&mut g, node, &V::Null, &mut HashMap::new())?;
    verify_links(&g)?;
    let fields = fields(&g, &V::Null, Some(&overrides))?;
    ensure!(
        overrides
            .keys()
            .all(|k| fields.iter().any(|f| &f.slot == k)),
        "代理控件缺少目标"
    );
    let mut host = node.clone();
    materialize_host(
        &mut host,
        &g,
        old,
        &fields,
        Host {
            scope: None,
            index: 0,
            overrides,
        },
    )?;
    *root = g;
    *node = host;
    Ok(())
}

/// 只有确实包含旧表才克隆整份工作流。任何一项不明确，返回错误并保留原始文档。
pub fn migrate<'a>(doc: &'a V, catalog: &V) -> Result<Cow<'a, V>> {
    if !pending(doc) {
        return Ok(Cow::Borrowed(doc));
    }
    let mut out = doc.clone();
    sync_counters(&mut out);
    for (sub, def) in subgraphs(doc).iter().enumerate() {
        let mut hosts = vec![];
        let g = graph_mut(&mut out, Some(sub));
        let old = list(&g["inputs"]).len();
        let mut changed = false;
        let mut primitives = HashMap::new();
        for scope in std::iter::once(None).chain((0..subgraphs(doc).len()).map(Some)) {
            for (index, n) in list(&graph(doc, scope)["nodes"])
                .iter()
                .enumerate()
                .filter(|(_, n)| n["type"] == def["id"])
            {
                if !entries(n).is_empty() {
                    changed = true;
                    ensure!(list(&def["widgets"]).is_empty(), "子图包含独立的旧控件定义");
                }
                let overrides = resolve_entries(g, n, catalog, &mut primitives)?;
                hosts.push(Host {
                    scope,
                    index,
                    overrides,
                });
            }
        }
        if !changed {
            continue;
        }
        verify_links(g)?;
        let fields = fields(g, catalog, None)?;
        let ports = json!({"inputs":g["inputs"]});
        for host in hosts {
            ensure!(
                host.overrides
                    .keys()
                    .all(|k| fields.iter().any(|f| &f.slot == k)),
                "代理控件缺少目标"
            );
            let n = &mut graph_mut(&mut out, host.scope)["nodes"][host.index];
            materialize_host(n, &ports, old, &fields, host)?;
        }
        sync_counters(&mut out);
    }
    ensure!(!pending(&out), "代理控件缺少子图定义");
    Ok(Cow::Owned(out))
}

/// 加载兼容层只改变内存中的表示，不标记文件已编辑。若离线没有足够的
/// 端口声明，保留原图，允许连接目录后显式重试。保存仍由用户发起。
pub fn prepare(doc: V, catalog: &V, normal: &str) -> (V, String) {
    match migrate(&doc, catalog) {
        Ok(Cow::Borrowed(_)) => (doc, normal.into()),
        Ok(Cow::Owned(converted)) => (
            converted,
            "已将旧代理控件转换为子图输入 · 未写入文件".into(),
        ),
        Err(e) => (doc, format!("保留旧代理控件 · {e} · 可从文件菜单重试")),
    }
}

//! TagCombiner 曾使用四个可选 STRING 输入，后来改用 2–50 个 V3 输入。
//! 某些跨版本保存的图同时带两组插槽，真正有连接的仍是旧组。只有精确
//! 识别两个上游版本后才允许转换，避免猜测同名第三方节点的参数含义。
use crate::{graph::*, prompt};
use anyhow::{Context, Result, bail, ensure};
use serde_json::{Value as V, json};
use std::collections::{HashMap, HashSet};

pub const CLASS: &str = "TagCombiner";
const UNIQUE: &str = "only_unique_diff";

#[derive(PartialEq, Eq, Copy, Clone, Debug)]
enum Kind {
    Fixed,
    Growing,
}
impl Kind {
    fn read(m: &V) -> Option<Self> {
        if prompt::spec(m, UNIQUE)[0] != "BOOLEAN" {
            return None;
        }
        let group = prompt::spec(m, "texts");
        let t = &group[1]["template"];
        if group[0] == crate::autogrow::TYPE
            && t["min"] == 2
            && t["max"] == 50
            && t["prefix"] == "text_"
            && t["input"]["required"]["text"][0] == "STRING"
        {
            return Some(Self::Growing);
        }
        if (1..=4).all(|i| prompt::spec(m, &format!("text_{i}"))[0] == "STRING") {
            return Some(Self::Fixed);
        }
        None
    }
    fn name(self, i: usize) -> String {
        match self {
            Self::Fixed => format!("text_{}", i + 1),
            Self::Growing => format!("texts.text_{i}"),
        }
    }
    fn size(self, n: usize) -> Result<usize> {
        match self {
            Self::Fixed => {
                ensure!(n <= 4, "旧版最多接入四路文本，未改动连接");
                Ok(4)
            }
            Self::Growing => {
                ensure!(n <= 50, "标签输入超过 50 路");
                Ok((n + 1).clamp(3, 50))
            }
        }
    }
}
fn parse_port(name: &str) -> Option<(Kind, usize)> {
    let (ty, i) = if let Some(raw) = name.strip_prefix("texts.text_") {
        (Kind::Growing, raw.parse::<usize>().ok()?)
    } else {
        (
            Kind::Fixed,
            name.strip_prefix("text_")?
                .parse::<usize>()
                .ok()?
                .checked_sub(1)?,
        )
    };
    if i >= if ty == Kind::Fixed { 4 } else { 50 } || ty.name(i) != name {
        return None;
    }
    Some((ty, i))
}
pub fn mismatched(n: &V, m: &V) -> bool {
    n["type"] == CLASS
        && Kind::read(m).is_some_and(|ty| {
            list(&n["inputs"])
                .iter()
                .filter_map(|p| parse_port(text(&p["name"])))
                .any(|(k, _)| k != ty)
        })
}

/// 编译副本只含已接线字段。缺槽位的旧图按参数顺序压紧，不能让服务器
/// 忽略无法识别的旧键。两组都有线时要求用户明确取舍，避免误拼接两份标签。
pub fn adapt(input: &mut V, m: &V) -> Result<()> {
    let Some(ty) = Kind::read(m) else {
        return Ok(());
    };
    let mut wires = Vec::new();
    for (name, v) in input.as_object().into_iter().flatten() {
        if name == UNIQUE {
            continue;
        }
        let (kind, i) = parse_port(name).context("TagCombiner 存在未知输入，无法转换")?;
        wires.push((kind, i, v.clone()));
    }
    if wires.iter().all(|(k, _, _)| *k == ty) {
        return Ok(());
    }
    ensure!(
        wires.iter().all(|(k, _, _)| *k != ty),
        "标签合并的两组输入都有连接，请保留其中一组"
    );
    ty.size(wires.len())?;
    wires.sort_by_key(|(_, i, _)| *i);
    let value = input[UNIQUE].clone();
    *input = json!({});
    if !value.is_null() {
        input[UNIQUE] = value;
    }
    for (i, (_, _, wire)) in wires.into_iter().enumerate() {
        input[ty.name(i)] = wire;
    }
    Ok(())
}

/// 显式修复时才写入画布。保留已占用端口的扩展字段、链接 ID、路径与目标节点。
/// 若普通或悬空线无法唯一映射，就丢弃副本，调用方不会创建撤销点。
pub fn repair(g: &V, idx: usize, m: &V) -> Result<V> {
    let ty = Kind::read(m).context("后端未声明支持的标签合并格式")?;
    let n = &g["nodes"][idx];
    ensure!(mismatched(n, m), "无需转换标签输入");
    let id = &n["id"];
    let mut occupied = HashSet::new();
    for field in ["links", "floatingLinks"] {
        for edge in list(&g[field]).iter().filter(|l| slot(l, 3) == id) {
            ensure!(occupied.insert(port(edge, 4)?), "同一输入上存在多条连线");
        }
    }
    let mut used = Vec::new();
    let mut unique = None;
    for (i, p) in list(&n["inputs"]).iter().enumerate() {
        if p["name"] == UNIQUE {
            ensure!(unique.replace((i, p.clone())).is_none(), "开关端口重复");
            continue;
        }
        let (kind, num) = parse_port(text(&p["name"])).context("存在未知标签端口")?;
        ensure!(p["type"] == "STRING", "标签端口类型异常");
        if occupied.contains(&i) || !p["link"].is_null() {
            used.push((kind, num, i, p.clone()))
        }
    }
    if used.iter().any(|a| a.0 == Kind::Fixed) && used.iter().any(|a| a.0 == Kind::Growing) {
        bail!("两组标签输入都有连线，请先断开其中一组");
    }
    used.sort_by_key(|a| a.1);
    ensure!(
        used.windows(2).all(|w| w[0].1 != w[1].1),
        "重复的标签输入号"
    );
    let mut map = HashMap::new();
    let mut ports = Vec::new();
    let count = ty.size(used.len())?;
    for i in 0..count {
        let mut p = if let Some((_, _, old, p)) = used.get(i) {
            map.insert(*old, i);
            p.clone()
        } else {
            json!({"type":"STRING","link":null})
        };
        p["name"] = json!(ty.name(i));
        let fields = p.as_object_mut().unwrap();
        fields.remove("localized_name");
        if ty == Kind::Fixed || i >= 2 {
            p["shape"] = json!(7);
        } else {
            fields.remove("shape");
        }
        ports.push(p);
    }
    if let Some((old, p)) = unique {
        map.insert(old, ports.len());
        ports.push(p);
    }
    let mut next = g.clone();
    next["nodes"][idx]["inputs"] = V::Array(ports);
    for field in ["links", "floatingLinks"] {
        for edge in next
            .get_mut(field)
            .and_then(V::as_array_mut)
            .into_iter()
            .flatten()
        {
            if slot(edge, 3) == id {
                let dest = map.get(&port(edge, 4)?).context("标签连线引用了未知端口")?;
                set_slot(edge, 4, json!(dest));
            }
        }
    }
    verify_links(&next)?;
    Ok(next)
}

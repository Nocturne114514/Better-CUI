//! DaSiWa 状态开关只控制工作流，不生成后端任务。按实例解析提升的开关值，
//! 同一子图定义被多次引用时，不能让最后一次遍历覆盖其它实例的状态。
use crate::{
    graph::*,
    prompt::{self, Boundary},
};
use anyhow::{Context, Result, ensure};
use serde_json::{Value as V, json};
use std::collections::{HashMap, HashSet};

pub const CLASS: &str = "DaSiWa_NodeStatusSwitch";

fn target(p: &V) -> bool {
    text(&p["name"]).starts_with("target_")
}

/// 只裁掉尾部闲置插槽，保留中间空位和附有悬空线的插槽，避免挪动现有边号。
/// 老文件可能只保留接线的 widget 插槽，所以从实际端口表计算目标数量。
pub fn slots(n: &mut V, parked: &[V]) {
    if n["type"] != CLASS {
        return;
    }
    let id = n["id"].clone();
    let Some(inputs) = n["inputs"].as_array_mut() else {
        return;
    };
    let mut count = inputs.iter().filter(|p| target(p)).count();
    let occupied = |i: usize, p: &V| {
        !p["link"].is_null()
            || parked
                .iter()
                .any(|f| f["target_id"] == id && f["target_slot"] == i)
    };
    let needed = (inputs
        .iter()
        .enumerate()
        .filter(|(i, p)| target(p) && occupied(*i, p))
        .count()
        + 1)
    .min(99);
    while count > needed
        && inputs
            .last()
            .is_some_and(|p| target(p) && !occupied(inputs.len() - 1, p))
    {
        inputs.pop();
        count -= 1;
    }
    if count < needed {
        let number =
            (1..=99).find(|k| !inputs.iter().any(|p| p["name"] == format!("target_{k:02}")));
        if let Some(k) = number {
            inputs.push(json!({"name":format!("target_{k:02}"),"type":"*","link":null}));
        }
    }
    if n["outputs"].is_null() || n["outputs"].as_array().is_some_and(Vec::is_empty) {
        n["outputs"] = json!([{"name":"enabled_out","type":"BOOLEAN","links":[],"slot_index":0}]);
    }
}

fn boolean(v: &V) -> Option<bool> {
    v.as_bool().or_else(|| text(v).parse().ok())
}

fn field(n: &V, i: usize, name: &str) -> V {
    let v = prompt::value(&n["widgets_values"], i, name);
    if v.is_null() {
        n["widgets_values_named"][name].clone()
    } else {
        v
    }
}

/// 常量节点既有按位置保存的 BOOLEAN，也有以名称为键的插件格式。
/// 不尝试运行用户插件或把后端计算结果伪装成可在本地获取的值。
fn constant(n: &V, port: usize) -> Option<bool> {
    let v = &n["widgets_values"];
    if n["type"] == "MiniMaxH3Director" {
        let i = prompt::names(n, &V::Null)
            .iter()
            .position(|k| k == "mode")?;
        let mode = field(n, i, "mode");
        match text(&n["outputs"][port]["name"]) {
            "inpaint_requested" => return Some(mode == "Image Inpaint"),
            "fl2va_requested" => {
                return Some(matches!(
                    text(&mode),
                    "T2VA" | "I2VA" | "FL2VA" | "L2VA" | "Image Inpaint"
                ));
            }
            _ => {}
        }
    }
    list(v)
        .iter()
        .find_map(V::as_bool)
        .or_else(|| list(v).iter().find_map(boolean))
        .or_else(|| v.as_object()?.values().find_map(boolean))
        .or_else(|| {
            list(&n["inputs"])
                .iter()
                .find_map(|p| boolean(&p["widget"]["value"]).or_else(|| boolean(&p["value"])))
        })
        .or_else(|| n["properties"].as_object()?.values().find_map(V::as_bool))
}

fn scope<'a>(doc: &'a V, path: &[&V]) -> &'a V {
    path.last()
        .and_then(|host| subgraphs(doc).iter().find(|g| g["id"] == host["type"]))
        .unwrap_or(doc)
}

/// 旧 Reroute 是实体节点；几何分线点不改变边的起点。将循环和缺边区分于
/// 未接线的本地开关，以免损坏的控制线意外启用昂贵的推理分支。
fn source<'a>(g: &'a V, mut id: &'a V) -> Result<(&'a V, usize)> {
    let mut seen = HashSet::new();
    loop {
        ensure!(seen.insert(key(id)), "状态开关分线循环");
        let edge = list(&g["links"])
            .iter()
            .find(|l| slot(l, 0) == id)
            .context("状态开关缺少控制线")?;
        let origin = slot(edge, 1);
        let output = port(edge, 2)?;
        if origin == &g["inputNode"]["id"] {
            return Ok((&V::Null, output));
        }
        let n = list(&g["nodes"])
            .iter()
            .find(|n| &n["id"] == origin)
            .context("找不到状态开关来源")?;
        if !text(&n["type"]).contains("Reroute") {
            return Ok((n, output));
        }
        id = &n["inputs"][0]["link"];
    }
}

/// 沿 enabled 链读取原始布尔值。每个开关独立解释触发方向，不能把上一个
/// 开关的 mute/bypass 或取反后的结果传给下一个开关。
pub fn enabled(doc: &V, mut path: &[&V], n: &V, depth: usize) -> Result<bool> {
    ensure!(depth < 128, "状态开关级联过深或存在循环");
    let local = boolean(&field(n, 0, "enabled")).unwrap_or(true);
    let Some(input) = list(&n["inputs"])
        .iter()
        .find(|p| p["name"] == "enabled" && !p["link"].is_null())
    else {
        return Ok(local);
    };
    let mut link = input["link"].clone();
    loop {
        let g = scope(doc, path);
        let (src, port) = source(g, &link)?;
        if !src.is_null() {
            return if src["type"] == CLASS {
                enabled(doc, path, src, depth + 1)
            } else {
                Ok(constant(src, port).unwrap_or(local))
            };
        }
        let (host, up) = path.split_last().context("状态开关边界缺少宿主")?;
        match prompt::boundary_input(g, host, port) {
            Boundary::Link(id) => {
                link = id;
                path = up;
            }
            Boundary::Value(v) => return Ok(v.as_ref().and_then(boolean).unwrap_or(local)),
        }
    }
}

type Address = (Option<usize>, usize);

#[derive(Default)]
pub struct Plan {
    // 执行和画布使用完整路径。目录诊断按定义聚合，只要一处启用就仍需要该插件。
    by_path: HashMap<String, i64>,
    aggregate: HashMap<Address, i64>,
    conflicts: HashSet<Address>,
}

impl Plan {
    pub fn read(doc: &V) -> Result<Self> {
        let mut plan = Self::default();
        if std::iter::once(doc)
            .chain(subgraphs(doc))
            .any(|g| list(&g["nodes"]).iter().any(|n| n["type"] == CLASS))
        {
            plan.visit(doc, None, &[], "", &mut 1_000_000)?;
        }
        Ok(plan)
    }

    /// 先在同层合并多个控制同一目标的开关，再按实例遍历子图。与原版一样，
    /// 同层以节点数组最后一个开关为准。限制共享子图展开量，不枚举无限路径。
    fn visit(
        &mut self,
        doc: &V,
        sub: Option<usize>,
        path: &[&V],
        prefix: &str,
        left: &mut usize,
    ) -> Result<()> {
        ensure!(path.len() <= 24, "状态开关所在子图嵌套过深");
        let g = graph(doc, sub);
        let nodes = list(&g["nodes"]);
        *left = left
            .checked_sub(nodes.len() + 1)
            .context("状态开关实例过多")?;
        let mut modes = HashMap::new();
        for n in nodes.iter().filter(|n| n["type"] == CLASS) {
            let on = enabled(doc, path, n, 0)?;
            let positive = field(n, 1, "trigger_on");
            let action = field(n, 2, "action");
            ensure!(
                matches!(text(&positive), "true → active" | "false → active")
                    && matches!(text(&action), "mute" | "bypass"),
                "未知的状态开关设置"
            );
            let mode = if on == text(&positive).starts_with("true") {
                0
            } else if action == "mute" {
                2
            } else {
                4
            };
            for p in list(&n["inputs"])
                .iter()
                .filter(|p| target(p) && !p["link"].is_null())
            {
                let (src, _) = source(g, &p["link"])?;
                if !src.is_null() {
                    modes.insert(key(&src["id"]), mode);
                }
            }
        }
        for (i, n) in nodes.iter().enumerate() {
            let id = key(&n["id"]);
            let mode = modes.get(&id).copied();
            if let Some(m) = mode {
                self.by_path.insert(format!("{prefix}{id}"), m);
                let address = (sub, i);
                let old = self.aggregate.entry(address).or_insert(m);
                if *old != m {
                    self.conflicts.insert(address);
                    *old = (*old).min(m);
                }
            }
            if matches!(mode.or_else(|| n["mode"].as_i64()), Some(2 | 4)) {
                continue;
            }
            if let Some(j) = subgraphs(doc).iter().position(|s| s["id"] == n["type"]) {
                ensure!(
                    !path.iter().any(|a| a["type"] == n["type"]),
                    "状态开关所在子图循环引用"
                );
                let mut down = path.to_vec();
                down.push(n);
                self.visit(doc, Some(j), &down, &format!("{prefix}{id}:"), left)?;
            }
        }
        Ok(())
    }

    pub fn mode(&self, n: &V, id: impl FnOnce() -> String) -> i64 {
        if !self.by_path.is_empty()
            && let Some(mode) = self.by_path.get(&id())
        {
            return *mode;
        }
        n["mode"].as_i64().unwrap_or(0)
    }

    pub fn reported(&self, sub: Option<usize>, i: usize, n: &V) -> i64 {
        self.aggregate
            .get(&(sub, i))
            .copied()
            .or_else(|| n["mode"].as_i64())
            .unwrap_or(0)
    }

    /// 只同步无歧义的定义。共享实例意见不一致时保留原始值，交给按路径读取的
    /// 画布和执行器分别计算，避免保存时令另一实例的开关失效。
    pub fn sync(&self, doc: &mut V) {
        for (&(sub, i), &mode) in &self.aggregate {
            let addr = (sub, i);
            if !self.conflicts.contains(&addr) {
                graph_mut(doc, sub)["nodes"][i]["mode"] = json!(mode);
            }
        }
    }
}

/// 在单次编辑的历史边界内调用。不要在 wire 中缩短输入表，批量改线过程中
/// 可能暂时有多个空位，旧端口索引要一直保留到所有边都写回之后。
pub fn after_edit(doc: &mut V, sub: Option<usize>) {
    let g = graph_mut(doc, sub);
    if list(&g["nodes"]).iter().any(|n| n["type"] == CLASS) {
        let parked = list(&g["floatingLinks"]).to_vec();
        for n in g["nodes"].as_array_mut().into_iter().flatten() {
            slots(n, &parked);
        }
    }
    if let Ok(plan) = Plan::read(doc) {
        plan.sync(doc);
    }
}

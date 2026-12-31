//! rgthree 的 -1/-2/-3 是提交指令。只有队列副本和执行图使用解析后的实际值，
//! 编辑中的节点保留指令。上次入队值属于文档会话，不写入撤销栈或文件。
use crate::graph::*;
use anyhow::{Context, Result, ensure};
use serde_json::{Value as V, json};
use std::{collections::BTreeMap, sync::LazyLock};
pub const CLASS: &str = "Seed (rgthree)";
pub const LIMIT: i64 = 1_i64 << 50;
pub type History = BTreeMap<(String, String), i64>;
pub static META: LazyLock<V> = LazyLock::new(
    || json!({"input":{"required":{"seed":["INT",{"default":0,"min":-LIMIT,"max":LIMIT}]}},"output":["INT"],"output_name":["SEED"]}),
);

/// 本机旧文件和原版新建按钮的序列化值不同。按钮只占位置，永远不作执行参数。
pub fn known(n: &V) -> bool {
    if n["type"] != CLASS {
        return false;
    }
    let v = list(&n["widgets_values"]);
    matches!(v.len(), 1 | 4 | 5)
        && v[0].is_i64()
        && v.iter().skip(1).all(|v| v.is_string() || v.is_null())
}

pub fn initialize(n: &mut V) {
    if n["type"] == CLASS {
        n["widgets_values"] = json!([-1, "", "", "okay"]);
        n["properties"]["randomMax"] = json!(LIMIT);
        n["properties"]["randomMin"] = json!(0);
        n["size"] = json!([280, 176]);
    }
}

fn id(g: &V, n: &V) -> (String, String) {
    (key(&g["id"]), key(&n["id"]))
}

pub fn last(history: &History, g: &V, n: &V) -> Option<i64> {
    history.get(&id(g, n)).copied()
}

fn range(n: &V) -> Result<std::ops::Range<i64>> {
    let prop = |key: &str, default: i64| -> Result<i64> {
        let v = &n["properties"][key];
        if v.is_null() || v == "" {
            return Ok(default);
        }
        let i = v
            .as_i64()
            .or_else(|| v.as_str()?.parse().ok())
            .or_else(|| v.as_f64().filter(|x| x.fract() == 0.).map(|x| x as i64))
            .context("随机种子上下限必须是整数")?;
        Ok(i.clamp(-LIMIT, LIMIT))
    };
    let lo = prop("randomMin", 0)?;
    let hi = prop("randomMax", LIMIT)?;
    let hi = if hi == 0 { LIMIT } else { hi };
    ensure!(lo < hi, "随机种子的上限需要大于下限");
    Ok(lo..hi)
}

fn random(n: &V) -> Result<i64> {
    // 原版用左闭右开区间并将恰好命中指令的结果替换成 0。
    let value = rand::random_range(range(n)?);
    Ok(if (-3..=-1).contains(&value) { 0 } else { value })
}

fn resolve(n: &V, last: Option<i64>) -> Result<i64> {
    let value = n["widgets_values"][0].as_i64().context("种子不是整数")?;
    let result = match value {
        -1 => None,
        -2 => last.map(|v| v + 1),
        -3 => last.map(|v| v - 1),
        _ => {
            ensure!((-LIMIT..=LIMIT).contains(&value), "种子超出允许范围");
            return Ok(value);
        }
    };
    match result {
        Some(v) if (-LIMIT..=LIMIT).contains(&v) && !(-3..=-1).contains(&v) => Ok(v),
        _ => random(n),
    }
}

#[derive(Clone, Copy, Debug)]
pub enum Button {
    Random,
    Fixed,
    Last,
    Increment,
    Decrement,
}
impl Button {
    pub fn label(self, last: Option<i64>) -> String {
        match self {
            Self::Random => "每次随机".into(),
            Self::Fixed => "生成固定随机值".into(),
            Self::Increment => "逐次递增".into(),
            Self::Decrement => "逐次递减".into(),
            Self::Last => {
                last.map_or_else(|| "使用上次入队值".into(), |v| format!("使用上次值 · {v}"))
            }
        }
    }
    pub fn enabled(self, n: &V, last: Option<i64>) -> bool {
        !crate::controls::linked(n)
            && (!matches!(self, Self::Last) || last.is_some_and(|v| n["widgets_values"][0] != v))
    }
}
pub const BUTTONS: [Button; 3] = [Button::Random, Button::Fixed, Button::Last];

fn put(n: &mut V, v: i64) {
    n["widgets_values"][0] = json!(v);
    if n["widgets_values_named"].is_object() {
        n["widgets_values_named"]["seed"] = json!(v);
    }
}

pub fn edit(n: &V, button: Button, last: Option<i64>) -> Result<V> {
    ensure!(known(n) && button.enabled(n, last), "此种子操作不可用");
    let value = match button {
        Button::Fixed => random(n)?,
        Button::Random => -1,
        Button::Increment => -2,
        Button::Decrement => -3,
        Button::Last => last.context("暂无已入队种子")?,
    };
    let mut out = n.clone();
    put(&mut out, value);
    Ok(out)
}

/// 通过编译后的完整路径定位根图或子图，不能按局部 ID 后缀查找。
/// 同一子图定义在文件中只有一个种子字段，其多个实例必须用同一数值才能从 PNG 复现。
pub(crate) fn locate(doc: &V, path: &str) -> Option<(Option<usize>, usize)> {
    let mut scope = None;
    let mut parts = path.split(':').peekable();
    while let Some(part) = parts.next() {
        let nodes = list(&graph(doc, scope)["nodes"]);
        let idx = nodes.iter().position(|n| key(&n["id"]) == part)?;
        if parts.peek().is_none() {
            return Some((scope, idx));
        }
        scope = Some(
            subgraphs(doc)
                .iter()
                .position(|g| g["id"] == nodes[idx]["type"])?,
        );
    }
    None
}

/// 只在实际 POST 之前调用。跳过未参与执行的分支与外接的 seed。
/// 返回待确认的值，网络错误或后端校验失败都不能推进下一次递增。
pub fn prepare(doc: &mut V, api: &mut V, history: &History) -> Result<History> {
    let mut used = History::new();
    for (path, item) in api.as_object_mut().context("无效执行图")? {
        if item["class_type"] != CLASS || item["inputs"]["seed"].is_array() {
            continue;
        }
        let (scope, idx) = locate(doc, path).context("无法定位种子节点")?;
        let g = graph_mut(doc, scope);
        let node = &g["nodes"][idx];
        ensure!(
            known(node) && !crate::controls::linked(node),
            "#{path} 无法解析种子控件"
        );
        let k = id(g, node);
        let v = if let Some(&seed) = used.get(&k) {
            seed
        } else {
            resolve(node, history.get(&k).copied())?
        };
        used.insert(k, v);
        item["inputs"]["seed"] = json!(v);
        put(&mut g["nodes"][idx], v);
    }
    Ok(used)
}

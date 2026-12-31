//! LoRA Manager 的合并器不使用 ComfyUI V3 模板。后端只公开前两个输入，
//! 其余编号由前端维护，旧版 a/b 名称仍可执行，不在读图时迁移。
use super::*;
use serde_json::json;

fn numbered(name: &str) -> Option<usize> {
    let digits = name.strip_prefix("lora_stack")?;
    digits
        .bytes()
        .all(|b| b.is_ascii_digit())
        .then(|| digits.parse().ok())?
}

pub(super) fn order(name: &str) -> Option<(usize, bool)> {
    // Python 先放显式 1、2，再追加 kwargs，然后按数值稳定排序。
    match name {
        "lora_stack_a" => Some((1, true)),
        "lora_stack_b" => Some((2, true)),
        _ => Some((
            numbered(name)?,
            !matches!(name, "lora_stack1" | "lora_stack2"),
        )),
    }
}

fn port(name: &str) -> V {
    json!({"name":name,"type":"LORA_STACK","link":null})
}

/// API 没有空槽。先按名称保留空洞，以免把第 10 路连到第 2 路。
pub fn restore(n: &mut V, input: &V) -> Result<()> {
    let mut last = 0;
    let mut legacy = false;
    for k in input.as_object().context("缺少栈输入")?.keys() {
        if matches!(k.as_str(), "lora_stack_a" | "lora_stack_b") {
            legacy = true;
        } else if let Some(i) = numbered(k) {
            ensure!((1..=4096).contains(&i), "LoRA 栈输入序号超出范围");
            last = last.max(i);
        }
    }
    let ports = n["inputs"].as_array_mut().context("缺少栈端口")?;
    let mut names: HashSet<_> = ports.iter().map(|p| key(&p["name"])).collect();
    if legacy && last == 0 {
        ports.clear();
        names.clear();
    }
    if last > 0 {
        for i in 1..=(last + 1).max(2) {
            let name = format!("lora_stack{i}");
            if names.insert(name.clone()) {
                ports.push(port(&name));
            }
        }
    }
    if legacy {
        for name in ["lora_stack_a", "lora_stack_b"] {
            if !ports.iter().any(|p| p["name"] == name) {
                ports.push(port(name));
            }
        }
    }
    Ok(())
}

/// 只移除本次断开的非末尾槽，保留未曾接线的空洞及悬空线。由 autogrow
/// 一次提交普通连线和悬空线的下标更新，以免编辑一半时后续连线指错槽位。
pub fn adjust(n: &mut V, old: &V, parked: &HashSet<usize>) -> Option<Vec<usize>> {
    let inputs = list(&n["inputs"]);
    let numbered_slots: Vec<_> = inputs
        .iter()
        .enumerate()
        .filter_map(|(i, p)| numbered(text(&p["name"])).map(|_| i))
        .collect();
    let last = *numbered_slots.last()?;
    let mut left = numbered_slots.len();
    let mut next = 1;
    let mut out = Vec::new();
    let mut mapping = Vec::new();
    let mut changed = false;
    let mut append = false;
    for (i, p) in inputs.iter().enumerate() {
        mapping.push(out.len());
        let mut item = p.clone();
        if numbered(text(&p["name"])).is_some() {
            let prior = &old["inputs"][i];
            if prior["name"] == p["name"] && prior["link"].is_null() != p["link"].is_null() {
                changed = true;
                if !p["link"].is_null() {
                    append |= i == last;
                } else if i != last && left > 2 && !parked.contains(&i) {
                    left -= 1;
                    continue;
                }
            }
            item["name"] = json!(format!("lora_stack{next}"));
            next += 1;
        }
        out.push(item);
    }
    if !changed {
        return None;
    }
    if append {
        out.push(port(&format!("lora_stack{next}")));
    }
    if inputs == out {
        return None;
    }
    n["inputs"] = V::Array(out);
    Some(mapping)
}

//! 实例提升控件的位置表和名称表可能一起错位。只在内部连接和控件类型都
//! 可证实时提供修复建议。读入、绘制、编译不会自动采纳，更不能猜测一整段偏移。
use crate::{graph::*, prompt, switches};
use serde_json::Value as V;

pub struct Suggestion {
    pub index: usize,
    pub name: String,
    pub replacement: V,
}

/// 只认语义明确的插件字段。COMBO 也可以是数字，所以仅对 LoRA 文件名
/// 要求字符串。保留用户手动选的合法值，即便它不同于内部控件的初始值。
fn valid(class: &str, field: &str, value: &V) -> Option<bool> {
    Some(match (class, field) {
        (switches::CLASS, "enabled") => value.is_boolean(),
        ("LoraLoaderModelOnly", "lora_name") => value.is_string(),
        ("LoraLoaderModelOnly", "strength_model") => value.is_number(),
        _ => return None,
    })
}

pub fn suggestions(doc: &V, host: &V, fields: &[String]) -> Vec<Suggestion> {
    let Some(g) = subgraphs(doc).iter().find(|g| g["id"] == host["type"]) else {
        return vec![];
    };
    let values = list(&host["widgets_values"]);
    if values.len() != fields.len() {
        return vec![];
    }
    let mut result = vec![];
    for (i, b) in list(&g["inputs"]).iter().enumerate() {
        let [edge] = list(&b["linkIds"]) else {
            continue;
        };
        let name = text(&b["name"]);
        let port = prompt::instance_input(g, host, i).map(|j| &host["inputs"][j]);
        if name.is_empty() || port.is_some_and(|p| !p["link"].is_null()) {
            continue;
        }
        let field = port
            .and_then(|p| p["widget"]["name"].as_str())
            .unwrap_or(name);
        let Some(index) = fields.iter().position(|f| f == field) else {
            continue;
        };
        if fields.iter().filter(|f| *f == field).count() != 1 {
            continue;
        }
        let Some(l) = list(&g["links"])
            .iter()
            .find(|l| slot(l, 0) == edge && slot(l, 1) == &g["inputNode"]["id"] && slot(l, 2) == i)
        else {
            continue;
        };
        let Some(n) = list(&g["nodes"]).iter().find(|n| &n["id"] == slot(l, 3)) else {
            continue;
        };
        let Ok(k) = crate::graph::port(l, 4) else {
            continue;
        };
        let input = &n["inputs"][k];
        let key = text(&input["widget"]["name"]);
        let class = text(&n["type"]);
        if input["link"] != *edge || valid(class, key, &values[index]) != Some(false) {
            continue;
        }
        let meta = crate::controls::editor_meta(n, &V::Null);
        let Some(j) = prompt::names(n, meta).iter().position(|s| s == key) else {
            continue;
        };
        let replacement = prompt::value(&n["widgets_values"], j, key);
        if valid(class, key, &replacement) == Some(true) {
            result.push(Suggestion {
                index,
                name: field.to_owned(),
                replacement,
            });
        }
    }
    result
}

pub fn apply(host: &mut V, proposals: Vec<Suggestion>) {
    for change in proposals {
        host["widgets_values"][change.index] = change.replacement;
    }
}

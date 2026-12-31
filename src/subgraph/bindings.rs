//! 提升控件保存在实例上，类型和候选项仍由最内层节点声明。只借用目录，
//! 不把大模型列表复制进工作流，也不把内部默认值写回其他实例。
use crate::{controls, graph::*, prompt};
use serde_json::Value as V;

pub struct Binding<'a> {
    pub class: &'a str,
    pub field: &'a str,
    pub label: &'a str,
    pub spec: &'a V,
}

impl Binding<'_> {
    pub fn multiline(&self) -> bool {
        self.spec[1]["multiline"] == true
            || matches!(
                (self.class, self.field),
                ("PrimitiveStringMultiline", "value")
                    | ("CLIPTextEncode", "text")
                    | ("TextEncodeQwenImageEditPlus", "prompt")
            )
    }
}

/// 浏览器重存时可以省略没有外接线的实例端口。按编译器的规则寻址，
/// 却不能把名称重复、断链或一拖多的边界当成某个确定控件的声明。
fn endpoint<'a>(g: &'a V, host: &V, name: &str) -> Option<(&'a V, &'a V, &'a V)> {
    let mut ports = list(&g["inputs"]).iter().enumerate().filter(|(i, b)| {
        let port = prompt::instance_input(g, host, *i).map(|j| &host["inputs"][j]);
        port.and_then(|p| p["widget"]["name"].as_str())
            .unwrap_or(text(&b["name"]))
            == name
    });
    let (i, b) = ports.next()?;
    if ports.next().is_some() {
        return None;
    }
    let [edge] = list(&b["linkIds"]) else {
        return None;
    };
    let mut links = list(&g["links"]).iter().filter(|l| slot(l, 0) == edge);
    let l = links.next()?;
    if edge.is_null()
        || links.next().is_some()
        || slot(l, 1).is_null()
        || slot(l, 1) != &g["inputNode"]["id"]
        || slot(l, 2) != i
    {
        return None;
    }
    let mut nodes = list(&g["nodes"]).iter().filter(|n| &n["id"] == slot(l, 3));
    let n = nodes.next()?;
    let input = &n["inputs"][port(l, 4).ok()?];
    if nodes.next().is_some() || input["link"] != *edge {
        return None;
    }
    Some((b, n, input))
}

/// 只在有唯一依据时覆盖通用编辑器。嵌套实例使用本层的协议名重新查找，
/// 显示标签始终取最外层。深度上限也覆盖循环定义。
pub fn resolve<'a>(defs: &'a [V], host: &V, name: &str, catalog: &'a V) -> Option<Binding<'a>> {
    let mut current = host;
    let mut field = name;
    let mut label = None;
    for _ in 0..24 {
        let g = defs.iter().find(|d| d["id"] == current["type"])?;
        let (b, n, input) = endpoint(g, current, field)?;
        label.get_or_insert(text(&b["label"]));
        let class = n["type"].as_str()?;
        if defs.iter().any(|d| d["id"] == class) {
            current = n;
            field = input["widget"]["name"]
                .as_str()
                .or_else(|| input["name"].as_str())?;
            continue;
        }
        let field = input["widget"]["name"].as_str().filter(|s| !s.is_empty())?;
        let meta = controls::editor_meta(n, catalog);
        // 动态选择会增删内部端口，不能只改实例上的一个值。
        let spec = if crate::dynamic::enabled(meta) {
            &V::Null
        } else {
            prompt::spec(meta, field)
        };
        return Some(Binding {
            class,
            field,
            label: label?,
            spec,
        });
    }
    None
}

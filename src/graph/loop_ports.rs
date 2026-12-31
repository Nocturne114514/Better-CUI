//! StartLoop、EndLoop 使用三个独立的 MatchType 模板。模板名只存在于
//! 目录里，画布上的列表项、循环携带值和最终输出分别由自己的上游定型。
use super::*;
use crate::prompt;

const MATCH: &str = "COMFY_MATCHTYPE_V3";

fn template(s: &V, name: &str) -> bool {
    s[0] == MATCH
        && s[1]["template"]["template_id"] == name
        && s[1]["template"]["allowed_types"] == "*"
}

/// 识别完整的内置模式组合，防止插件只复用了同名控件。
pub(crate) fn start_schema(m: &V) -> bool {
    let mode = prompt::spec(m, "mode");
    mode[0] == crate::dynamic::TYPE
        && template(prompt::spec(m, "initial_iteration_value"), "carried_value")
        && m["output_matchtypes"][3] == "list_item"
        && m["output_matchtypes"][4] == "carried_value"
        && m["output"][3] == MATCH
        && m["output"][4] == MATCH
        && prompt::options(mode).iter().any(|opt| {
            opt["key"] == "List" && template(&opt["inputs"]["required"]["list"], "list_item")
        })
}

pub(crate) fn initialize(n: &mut V, m: &V) {
    let (ports, outputs): (&[&str], &[usize]) = match text(&n["type"]) {
        "StartLoop" if start_schema(m) => (&["initial_iteration_value", "mode.list"], &[3, 4]),
        "EndLoop"
            if template(prompt::spec(m, "output_value"), "output_value")
                && template(prompt::spec(m, "next_iteration_value"), "carried_value")
                && m["output_matchtypes"][0] == "output_value"
                && m["output"][0] == MATCH =>
        {
            (&["output_value", "next_iteration_value"], &[0])
        }
        _ => return,
    };
    for p in n["inputs"].as_array_mut().unwrap() {
        if ports.contains(&text(&p["name"])) && p["type"] == MATCH {
            p["type"] = json!("*");
        }
    }
    for &i in outputs {
        n["outputs"][i]["type"] = json!("*");
    }
}

/// 原生组合框把模式专属的端口放在 mode 和 cache_iterations 之间。
/// 重排后更新从旧槽到新槽的映射，保留尾部控件连接以及悬空线段。
pub(crate) fn arrange(ports: &mut Vec<V>, mapping: &mut [Option<usize>], list_mode: bool) {
    if list_mode && !ports.iter().any(|p| p["name"] == "mode.list") {
        ports.push(json!({"name":"mode.list","type":"*","link":null}));
    }
    let mut tagged: Vec<_> = ports.drain(..).enumerate().collect();
    tagged.sort_by_key(|(_, p)| match text(&p["name"]) {
        "parent_iteration" => 0,
        "initial_iteration_value" => 1,
        "mode" => 2,
        "mode.start_iteration_index" | "mode.num_iterations" | "mode.list" => 3,
        "mode.max_iteration" => 4,
        "mode.step" => 5,
        "cache_iterations" => 6,
        _ => 7,
    });
    let mut permutation = vec![0; tagged.len()];
    for (old, p) in tagged {
        permutation[old] = ports.len();
        ports.push(p);
    }
    for slot in mapping.iter_mut().flatten() {
        *slot = permutation[*slot];
    }
}

/// next_iteration_value 跟随循环的携带值，不能决定 EndLoop.outputs。
pub(crate) fn output(n: &V, i: usize) -> Option<usize> {
    let (out, name) = match (text(&n["type"]), text(&n["inputs"][i]["name"])) {
        ("StartLoop", "mode.list") => (3, "list_item"),
        ("StartLoop", "initial_iteration_value") => (4, "current_iteration_value"),
        ("EndLoop", "output_value") => (0, "outputs"),
        _ => return None,
    };
    (n["outputs"][out]["name"] == name && n["inputs"][i]["type"] == "*").then_some(out)
}

/// 只沿受影响的输出查找，不能把循环计数、条件或另一条携带值一起改型。
/// 先收集再写回，遇到不兼容的下游时原图保持不变。用槽位去重终止环路。
#[derive(Default)]
struct Plan {
    ports: Vec<(usize, usize)>,
    edges: Vec<usize>,
}
fn plan(g: &V, first: (usize, usize), ty: &V) -> Result<Plan> {
    let mut result = Plan::default();
    let mut stack = vec![first];
    let mut seen = HashSet::new();
    while let Some((i, out)) = stack.pop() {
        if !seen.insert((i, out)) {
            continue;
        }
        result.ports.push((i, out));
        for link in list(&g["nodes"][i]["outputs"][out]["links"]) {
            let Some((idx, l)) = list(&g["links"])
                .iter()
                .enumerate()
                .find(|(_, l)| slot(l, 0) == link)
            else {
                continue;
            };
            let input = port(l, 4)?;
            let node = list(&g["nodes"])
                .iter()
                .position(|n| n["id"] == *slot(l, 3));
            let dest = endpoint_port(g, (node, input), false);
            ensure!(
                compatible(text(ty), text(&dest["type"])),
                "循环输出与下游不兼容，请先断开下游连线"
            );
            if let Some(j) = node
                && let Some(next) = output(&g["nodes"][j], input)
            {
                stack.push((j, next));
            }
            result.edges.push(idx);
        }
    }
    Ok(result)
}

pub(crate) fn check(g: &V, i: usize, input: usize, ty: &V) -> Result<()> {
    if let Some(out) = output(&g["nodes"][i], input) {
        plan(g, (i, out), ty)?;
    }
    Ok(())
}

/// 调用方在改线前已校验目标。断开输入时传入通配，允许保留下游接线。
pub(crate) fn propagate(g: &mut V, i: usize, out: usize, ty: &V) {
    let Ok(changes) = plan(g, (i, out), ty) else {
        return;
    };
    for (idx, slot) in changes.ports {
        g["nodes"][idx]["outputs"][slot]["type"] = ty.clone();
    }
    for idx in changes.edges {
        set_slot(&mut g["links"][idx], 5, ty.clone());
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::{api_import, dynamic};

    pub(crate) fn catalog() -> V {
        let kind = |t: &str| json!([MATCH,{"template":{"allowed_types":"*","template_id":t}}]);
        json!({
            "StartLoop":{"input":{"required":{"mode":[dynamic::TYPE,{"options":[
                {"key":"simple","inputs":{"required":{"num_iterations":["INT",{"default":4}]}}},
                {"key":"For","inputs":{"required":{"max_iteration":["INT",{"default":4}],"start_iteration_index":["INT",{"default":0}],"step":["INT",{"default":1}]}}},
                {"key":"List","inputs":{"required":{"list":kind("list_item")}}}
            ]}],"cache_iterations":["BOOLEAN",{"default":false}]},"optional":{
                "parent_iteration":["INT",{"forceInput":true}],"initial_iteration_value":kind("carried_value")}},
                "input_order":{"required":["mode","cache_iterations"],"optional":["parent_iteration","initial_iteration_value"]},
                "output":["INT","BOOLEAN","BOOLEAN",MATCH,MATCH],
                "output_name":["iteration_index","is_first","is_last","list_item","current_iteration_value"],
                "output_matchtypes":[null,null,null,"list_item","carried_value"]},
            "EndLoop":{"input":{"required":{"accumulate":["BOOLEAN"]},"optional":{
                "output_value":kind("output_value"),"next_iteration_value":kind("carried_value")}},
                "input_order":{"optional":["output_value","next_iteration_value"],"required":["accumulate"]},
                "output":[MATCH],"output_name":["outputs"],"output_matchtypes":["output_value"],"output_is_list":[true]},
            "Values":{"input":{"required":{}},"output":["STRING","INT","BOOLEAN"]},
            "Sink":{"input":{"required":{"source":["*",{}]}},"output_node":true,"output":[]}
        })
    }

    fn graph_api() -> V {
        json!({
            "1":{"class_type":"Values","inputs":{}},
            "2":{"class_type":"StartLoop","inputs":{"mode":"List","mode.list":["1",0],"initial_iteration_value":["1",1],"cache_iterations":["1",2]}},
            "3":{"class_type":"EndLoop","inputs":{"output_value":["2",3],"next_iteration_value":["2",4],"accumulate":true}},
            "4":{"class_type":"Sink","inputs":{"source":["3",0]}}
        })
    }

    #[test]
    fn loop_ports_two_types_detach_reconnect_and_protect_sink() -> Result<()> {
        let cat = catalog();
        let api = graph_api();
        let mut g = api_import::restore(&api, &cat)?;
        verify_links(&g)?;
        let out = prompt::compile(&g, &cat)?;
        for id in ["1", "2", "3", "4"] {
            assert_eq!(out[id]["inputs"], api[id]["inputs"]);
        }
        let n = &g["nodes"][1];
        assert_eq!(n["inputs"][3]["name"], "mode.list");
        assert_eq!(n["inputs"][3]["type"], "*");
        assert_eq!(n["outputs"][3]["type"], "STRING");
        assert_eq!(n["outputs"][4]["type"], "INT");
        assert_eq!(g["nodes"][2]["outputs"][0]["type"], "STRING");
        assert_eq!(g["nodes"][2]["outputs"][0]["shape"], 6);
        let left = n["inputs"][3]["link"].clone();
        disconnect(&mut g, &left);
        assert!(
            prompt::compile(&g, &cat)
                .unwrap_err()
                .to_string()
                .contains("mode.list")
        );
        assert_eq!(g["nodes"][2]["outputs"][0]["type"], "*");
        assert_eq!(g["nodes"][1]["outputs"][4]["type"], "INT");
        connect(&mut g, (0, 1), (1, 3))?;
        assert_eq!(g["nodes"][2]["outputs"][0]["type"], "INT");
        assert!(list(&g["links"]).iter().all(|l| slot(l, 5) != "STRING"));
        g["nodes"][3]["inputs"][0]["type"] = json!("INT");
        let before = g.clone();
        assert!(connect(&mut g, (0, 0), (1, 3)).is_err());
        assert_eq!(g, before);
        verify_links(&g)
    }

    #[test]
    fn loop_ports_modes_retain_cache_wire_and_order() -> Result<()> {
        let cat = catalog();
        let mut g = api_import::restore(&graph_api(), &cat)?;
        let m = &cat["StartLoop"];
        let change = |g: &V, mode: &str| {
            let mut n = g["nodes"][1].clone();
            let keys = prompt::names(&n, m);
            n["widgets_values"][0] = json!(mode);
            dynamic::changed(g, 1, n, m, &keys)
        };
        assert!(change(&g, "For").is_err());
        let id = g["nodes"][1]["inputs"][3]["link"].clone();
        disconnect(&mut g, &id);
        for (mode, slot) in [("For", 6usize), ("simple", 4), ("List", 4)] {
            g = change(&g, mode)?;
            verify_links(&g)?;
            let n = &g["nodes"][1];
            if mode == "For" {
                assert_eq!(n["widgets_values"], json!(["For", 0, 4, 1, false]));
            }
            assert_eq!(n["inputs"][slot]["name"], "cache_iterations");
            assert!(!n["inputs"][slot]["link"].is_null());
            assert_eq!(
                list(&n["inputs"]).iter().any(|p| p["name"] == "mode.list"),
                mode == "List"
            );
        }
        Ok(())
    }
}

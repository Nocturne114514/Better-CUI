//! 原版 ComfySwitchNode 的两个数据输入共用一个 MatchType 模板。
//! 只在创建和改线时更新端口，加载已有画布不移位，也不重写插件的其他模板。
use super::*;

const CLASS: &str = "ComfySwitchNode";
const MATCH: &str = "COMFY_MATCHTYPE_V3";

pub(crate) fn initialize(n: &mut V, m: &V) {
    if n["type"] != CLASS
        || m["output_matchtypes"] != json!(["switch"])
        || m["output"] != json!([MATCH])
        || list(&n["inputs"]).len() != 3
        || crate::prompt::spec(m, "switch")[0] != "BOOLEAN"
        || !["on_false", "on_true"].iter().all(|k| {
            let s = crate::prompt::spec(m, k);
            s[0] == MATCH
                && s[1]["template"]["template_id"] == "switch"
                && s[1]["template"]["allowed_types"] == "*"
        })
    {
        return;
    }
    let ports = n["inputs"].as_array_mut().unwrap();
    // 原版的控制开关排在两个数据端口之后。
    ports.sort_by_key(|p| match text(&p["name"]) {
        "on_false" => 0,
        "on_true" => 1,
        _ => 2,
    });
    for p in &mut ports[..2] {
        p["type"] = json!("*");
    }
    n["outputs"][0]["type"] = json!("*");
}

/// 按名字找另一支，兼容旧画布的不同端口顺序。控制端口不参与类型推断。
fn other(n: &V, i: usize) -> Option<usize> {
    if n["type"] != CLASS
        || list(&n["inputs"]).len() != 3
        || list(&n["outputs"]).len() != 1
        || !n["outputs"][0]["type"].is_string()
    {
        return None;
    }
    let name = match text(&n["inputs"][i]["name"]) {
        "on_false" => "on_true",
        "on_true" => "on_false",
        _ => return None,
    };
    list(&n["inputs"]).iter().position(|p| p["name"] == name)
}

/// 仅有一侧接线时，已连接的插槽仍为 *。替换它之前需确认已有下游
/// 可以继续使用同种数据，不能默默改变现有连线的含义。
pub(crate) fn check(n: &V, i: usize, ty: &V) -> Result<()> {
    if let Some(j) = other(n, i) {
        let output = &n["outputs"][0];
        ensure!(
            (n["inputs"][j]["link"].is_null() && list(&output["links"]).is_empty())
                || compatible(text(ty), text(&output["type"])),
            "开关两侧与输出类型不匹配"
        );
    }
    Ok(())
}

/// 一侧连接时约束另一侧，两侧都连接时显示共同类型，清空时回到通配。
pub(super) fn update(n: &mut V, i: usize, ty: Option<&V>) {
    let Some(j) = other(n, i) else { return };
    let peer = !n["inputs"][j]["link"].is_null();
    let output = &n["outputs"][0];
    let kind = match ty {
        Some(t) if t != "*" => t.clone(),
        _ if peer || !list(&output["links"]).is_empty() => output["type"].clone(),
        _ => json!("*"),
    };
    n["outputs"][0]["type"] = kind.clone();
    n["inputs"][i]["type"] = if peer { kind.clone() } else { json!("*") };
    n["inputs"][j]["type"] = if ty.is_some() { kind } else { json!("*") };
}

#[test]
fn match_switch_restore_wire_and_reset() -> Result<()> {
    let branch = json!([MATCH,{"template":{"template_id":"switch","allowed_types":"*"}}]);
    let m = json!({(CLASS):{"input":{"required":{"switch":["BOOLEAN",{}]},
        "optional":{"on_true":branch,"on_false":branch}},
        "output":[MATCH],"output_name":["output"],"output_matchtypes":["switch"]},
        "Source":{"input":{"required":{}},"output":["STRING"]}});
    let api = json!({"1":{"class_type":"Source","inputs":{}},"2":{"class_type":"Source","inputs":{}},
        "3":{"class_type":CLASS,"inputs":{"on_true":["2",0],"on_false":["1",0],"switch":false}}});
    let mut doc = crate::api_import::restore(&api, &m)?;
    verify_links(&doc)?;
    assert_eq!(
        crate::prompt::export_graph(&doc, &m)?["3"]["inputs"],
        api["3"]["inputs"]
    );
    let n = &doc["nodes"][2];
    assert_eq!(n["inputs"][0]["name"], "on_false");
    assert_eq!(n["inputs"][1]["name"], "on_true");
    for p in [&n["inputs"][0], &n["inputs"][1], &n["outputs"][0]] {
        assert_eq!(p["type"], "STRING");
    }
    let left = n["inputs"][0]["link"].clone();
    let right = n["inputs"][1]["link"].clone();
    disconnect(&mut doc, &left);
    assert_eq!(doc["nodes"][2]["inputs"][1]["type"], "*");
    assert_eq!(doc["nodes"][2]["inputs"][0]["type"], "STRING");
    disconnect(&mut doc, &right);
    assert_eq!(doc["nodes"][2]["outputs"][0]["type"], "*");
    connect(&mut doc, (0, 0), (2, 0))?;
    doc["nodes"][1]["outputs"][0]["type"] = json!("IMAGE");
    let before = doc.clone();
    assert!(connect(&mut doc, (1, 0), (2, 1)).is_err());
    assert_eq!(doc, before);
    verify_links(&doc)
}

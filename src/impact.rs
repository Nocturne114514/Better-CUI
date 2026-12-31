//! Impact 8.28.2 与 WeiLin 0.0.72 中需要前端参与的控件。
//! 离线表只恢复编辑布局，编译仍以目标后端实际安装的插件为准。
use crate::{graph::*, prompt};
use serde_json::{Value as V, json};
use std::{collections::HashSet, sync::LazyLock};

pub const SWITCH: &str = "ImpactSwitch";
pub const WL: &str = "WeiLinPromptUIWithoutLora";
pub const DETAIL: &str = "DetailerForEachAutoRetry";
pub const BUTTON: &str = "打开提示词编辑器";
pub static META: LazyLock<V> = LazyLock::new(|| {
    serde_json::from_str(include_str!("impact.json")).expect("已校验的插件控件声明")
});

pub fn supported(class: &str) -> bool {
    META.get(class).is_some()
}

/// 末项来自本地编辑按钮，新建为空串，部分旧文档序列化为 null 或省略。
pub fn weilin(n: &V) -> bool {
    let v = list(&n["widgets_values"]);
    n["type"] == WL
        && matches!(v.len(), 4 | 5)
        && v[0].is_string()
        && v[1].is_boolean()
        && v[2].is_string()
        && v[3].is_string()
        && v.get(4).is_none_or(|b| b.is_null() || b == "")
}

pub fn offline(n: &V) -> Option<&'static V> {
    let class = text(&n["type"]);
    let m = META.get(class)?;
    if class == WL {
        return weilin(n).then_some(m);
    }
    let values = list(&n["widgets_values"]);
    let keys = prompt::names(n, m);
    // 不能用较新版本的声明覆盖未知的旧布局，尤其是 seed 后的前端策略。
    let valid = keys.len() == values.len()
        && keys.iter().zip(values).all(|(k, v)| {
            let spec = prompt::spec(m, k);
            match text(&spec[0]) {
                "INT" | "FLOAT" => v.is_number(),
                "BOOLEAN" => v.is_boolean(),
                "STRING" => v.is_string(),
                _ if k == "control_after_generate" => v.is_string(),
                _ if spec[0].is_array() => v.is_string() || v.is_null(),
                _ => false,
            }
        });
    valid.then_some(m)
}

fn linked(n: &V, k: &str) -> bool {
    list(&n["inputs"])
        .iter()
        .any(|p| !p["link"].is_null() && (p["name"] == k || p["widget"]["name"] == k))
}

pub fn hidden(n: &V, k: &str) -> bool {
    matches!(k, "temp_str" | "random_template") && weilin(n) && !linked(n, k)
}

/// 缓存与正文可能来自不同次编辑。只按明确的点击追加一个标签，
/// 对 JSON 包装的正文和外部连线不提供拼接，避免破坏结构或误改备用值。
pub fn tags(ui: &mut egui::Ui, n: &V, values: &mut V) {
    ui.collapsing("已保存的提示词标签", |ui| {
        let raw = text(&values[2]);
        let Some(V::Array(tags)) = (raw.len() <= 256 * 1024)
            .then(|| serde_json::from_str(raw).ok())
            .flatten()
        else {
            ui.weak("没有可显示的标签，原始数据保留。");
            return;
        };
        let enabled = !linked(n, "positive")
            && !linked(n, "temp_str")
            && !text(&values[0]).trim_start().starts_with(['{', '[']);
        ui.weak(if enabled {
            "点击标签追加到正文，保留原始标签记录。"
        } else {
            "已接线或结构化提示词，仅供查看。"
        });
        ui.horizontal_wrapped(|ui| {
            for tag in tags.iter().take(512) {
                let token = text(&tag["text"]).trim();
                if token.is_empty() || tag["isHidden"] == true || tag["isPunctuation"] == true {
                    continue;
                }
                if ui
                    .add_enabled(enabled, egui::Button::new(token))
                    .on_hover_text(text(&tag["translate"]))
                    .clicked()
                {
                    let old = text(&values[0]).trim_end();
                    let sep = if old.is_empty() {
                        ""
                    } else if old.ends_with(',') {
                        " "
                    } else {
                        ", "
                    };
                    values[0] = json!(format!("{old}{sep}{token}"));
                }
            }
        });
    });
}

pub fn hint(n: &V) -> Option<(&'static str, bool)> {
    if n["type"] != SWITCH {
        return None;
    }
    if linked(n, "select") {
        return Some(("分支序号由上游决定", false));
    }
    let index = n["widgets_values"][0].as_u64()?;
    Some(if !linked(n, &format!("input{index}")) {
        ("选中的分支尚未连接", true)
    } else if n["widgets_values"][1] == true {
        ("提交时选择分支", false)
    } else {
        ("执行时按需读取选中分支", false)
    })
}

fn data(p: &V) -> bool {
    text(&p["name"])
        .strip_prefix("input")
        .is_some_and(|s| s.parse::<usize>().is_ok())
}

/// 输入先接线和输出先接线都能确定通配类型。辅助的标签和序号不参与传播。
pub fn specialize(n: &mut V, input: Option<usize>, ty: &V) {
    if n["type"] != SWITCH
        || input.is_some_and(|i| !data(&n["inputs"][i]))
        || !ty.is_string()
        || matches!(text(ty), "" | "*")
        || n["outputs"][0]["type"] != "*"
    {
        return;
    }
    if list(&n["inputs"])
        .iter()
        .any(|p| data(p) && p["type"] != "*" && p["type"] != *ty)
    {
        return;
    }
    for p in n["inputs"]
        .as_array_mut()
        .into_iter()
        .flatten()
        .filter(|p| data(p))
    {
        p["type"] = ty.clone();
    }
    for k in ["type", "name", "label"] {
        n["outputs"][0][k] = ty.clone();
    }
}

/// 与 LiteGraph 相同，控制端口可能夹在任意两个 inputN 之间，也可能被省略。
/// 返回旧槽到新槽的映射供普通边和悬空线共用。仅改线触发，不在打开文件时修图。
pub fn adjust(n: &mut V, prior: &V, parked: &HashSet<usize>) -> Option<Vec<usize>> {
    let ports = list(&n["inputs"]);
    let mut out = Vec::new();
    let mut map = Vec::new();
    let mut count: usize = 0;
    let mut seen = 0;
    let mut tail = false;
    let mut changed = false;
    let mut removed = false;
    for (i, p) in ports.iter().enumerate() {
        map.push(out.len());
        if matches!(text(&p["name"]), "select" | "sel_mode") {
            out.push(p.clone());
            continue;
        }
        seen += 1;
        if p["name"] != format!("input{seen}") {
            return None;
        }
        let old = &prior["inputs"][i];
        let occupied = !p["link"].is_null() || parked.contains(&i);
        if old["link"] != p["link"] {
            changed = true;
            if old["name"] == p["name"] && !old["link"].is_null() && !occupied {
                removed = true;
                continue;
            }
        }
        tail = !occupied;
        count += 1;
        let mut item = p.clone();
        item["name"] = json!(format!("input{count}"));
        out.push(item);
    }
    if !changed {
        return None;
    }
    if !tail {
        out.push(
            json!({"name":format!("input{}",count+1),"type":n["outputs"][0]["type"],"link":null}),
        );
    }
    if out == ports {
        return None;
    }
    n["inputs"] = V::Array(out);
    // 上游断开最后一路会给出 0，后端 select 最小为 1。保留可重新接线的合法起点。
    let max = count.saturating_sub(usize::from(tail)).max(1);
    if removed
        && !linked(n, "select")
        && n["widgets_values"][0]
            .as_u64()
            .is_some_and(|v| v > max as u64)
    {
        n["widgets_values"][0] = json!(max);
        if n["widgets_values_named"].is_object() {
            n["widgets_values_named"]["select"] = json!(max);
        }
    }
    Some(map)
}

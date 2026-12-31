//! 原版 VIDEO_EDIT 是没有插槽的对象控件。外层字段名和内层分区名都必须保留，
//! 例如 VideoTrim 收到 inputs.trim.trim.start_time，既不是字符串也不是数组。
use crate::{graph::*, prompt};
use serde_json::{Value as V, json};

pub(crate) mod reference;

pub const TRIM: &str = "VideoTrim";
pub const CROP: &str = "VideoCrop";

/// 仅使用已核实的无损直通默认值。旧服务器仍可走 PreviewAny 查看文字描述。
pub fn preview(catalog: &V) -> bool {
    let m = &catalog[TRIM];
    let s = prompt::spec(m, "trim");
    let t = &s[1]["default"]["trim"];
    m["output_node"] == true
        && prompt::spec(m, "video")[0] == "VIDEO"
        && s[0] == "VIDEO_EDIT"
        && s[1]["socketless"] == true
        && t["start_time"].as_f64() == Some(0.)
        && t["duration"].as_f64() == Some(0.)
        && prompt::spec(m, "strict_duration")[1]["default"] == false
}

pub fn field(n: &V) -> Option<&'static str> {
    let v = list(&n["widgets_values"]);
    match text(&n["type"]) {
        TRIM if v.len() == 2
            && v[1].is_boolean()
            && ["start_time", "duration"]
                .iter()
                .all(|&k| v[0]["trim"][k].as_f64().is_some_and(f64::is_finite)) =>
        {
            Some("trim")
        }
        CROP if v.len() == 1
            && ["x", "y", "width", "height"].iter().all(|&k| {
                v[0]["crop"][k]
                    .as_u64()
                    .is_some_and(|x| x <= i32::MAX as u64)
            }) =>
        {
            Some("crop")
        }
        _ => None,
    }
}

/// 操作渲染用的矩形时写入像素整数。原始 0 表示使用整幅，打开和取消不能将它展开。
pub fn full(n: &V) -> bool {
    field(n).is_some_and(|k| {
        n["widgets_values"][0][k]
            .as_object()
            .is_some_and(|p| p.values().all(|v| v.as_f64() == Some(0.)))
    })
}

pub fn reset(n: &mut V) {
    let Some(k) = field(n) else { return };
    let section = &mut n["widgets_values"][0][k];
    for name in if k == "trim" {
        &["start_time", "duration"][..]
    } else {
        &["x", "y", "width", "height"][..]
    } {
        section[name] = json!(0);
    }
}
pub fn summary(n: &V, k: &str) -> String {
    let s = &n["widgets_values"][0][k];
    if k == "trim" {
        let start = s["start_time"].as_f64().unwrap_or_default();
        let duration = s["duration"].as_f64().unwrap_or_default();
        if duration == 0. {
            format!("{start:.3} 秒至片尾")
        } else {
            format!("{start:.3} – {:.3} 秒", start + duration)
        }
    } else if full(n) {
        "完整画幅".into()
    } else {
        format!("({}, {})  {} × {}", s["x"], s["y"], s["width"], s["height"])
    }
}

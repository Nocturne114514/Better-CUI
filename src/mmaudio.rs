//! 标准 MMAudio 的离线表单。两版声明由 scripts/compat/stage_mmaudio.py 对照。
//! 不注册推理节点，不读取模型目录。定制的 TimelineSampler 和 MuxToSource
//! 具有不同的接线与参数协议。显式创建的试听副本见 app/timing/portable.rs。
use crate::{
    graph::{list, text},
    prompt,
};
use serde_json::Value as V;
use std::sync::LazyLock;

pub const SAMPLER: &str = "MMAudioSampler";
const MODEL: &str = "MMAudioModelLoader";
const FEATURES: &str = "MMAudioFeatureUtilsLoader";
const VOCODER: &str = "MMAudioVoCoderLoader";

static META: LazyLock<V> = LazyLock::new(|| {
    serde_json::from_str(include_str!("mmaudio.json")).expect("已验证的 MMAudio 控件声明")
});

pub fn supported(class: &str) -> bool {
    matches!(class, SAMPLER | MODEL | FEATURES | VOCODER)
}

/// 只对已确认的模型下拉框保留空目录的 null。刚创建的采样器也有同名的
/// mmaudio_model 输入，但它是模型连线，不能误判为本地文件选择。
pub fn model_field(class: &str, key: &str) -> bool {
    matches!(
        (class, key),
        (MODEL, "mmaudio_model")
            | (VOCODER, "vocoder_model")
            | (FEATURES, "vae_model" | "synchformer_model" | "clip_model")
    )
}

/// 浏览器重存后会省略未接线的控件端口。对剩余端口按声明顺序校验，
/// 具名表只核对键集合，避免 JSON 重排导致两个提示词或多个模型文件互换。
pub fn offline(node: &V) -> Option<&'static V> {
    let class = text(&node["type"]);
    if !supported(class) {
        return None;
    }
    let meta = &META[class];
    let values = node["widgets_values"].as_array()?;
    // 传入完整静态声明，使 names 不会再次进入无目录的回退分支。
    let names = prompt::names(node, meta);
    if names.len() != values.len()
        || (class == SAMPLER && names.get(4)?.as_str() != "control_after_generate")
    {
        return None;
    }
    if !node["widgets_values_named"].is_null() {
        let map = node["widgets_values_named"].as_object()?;
        if !map.is_empty()
            && (map.len() != names.len() || names.iter().any(|k| !map.contains_key(k)))
        {
            return None;
        }
    }
    let mut order = names.iter();
    for port in list(&node["inputs"]) {
        let name = port["name"].as_str()?;
        let spec = prompt::spec(meta, name);
        if spec.is_null() {
            return None;
        }
        let kind = if spec[0].is_array() {
            "COMBO"
        } else {
            text(&spec[0])
        };
        if port["type"] != kind {
            return None;
        }
        if prompt::widget(spec) {
            if port["widget"]["name"] != name {
                return None;
            }
            order.find(|k| *k == name)?;
        } else if !port["widget"].is_null() {
            return None;
        }
    }
    for (key, value) in names.iter().zip(values) {
        let spec = prompt::spec(meta, key);
        let valid = if model_field(class, key) {
            value.is_null() || value.is_string()
        } else if spec[0].is_array() {
            // 保留旧版留下的非空枚举值，不自动选取列表首项。
            value.is_string()
        } else {
            match text(&spec[0]) {
                "INT" => value.is_i64() || value.is_u64(),
                "FLOAT" => value.is_number(),
                "BOOLEAN" => value.is_boolean(),
                "STRING" => value.is_string(),
                _ => {
                    key == "control_after_generate"
                        && matches!(
                            text(value),
                            "randomize" | "fixed" | "increment" | "decrement"
                        )
                }
            }
        };
        if !valid {
            return None;
        }
    }
    Some(meta)
}

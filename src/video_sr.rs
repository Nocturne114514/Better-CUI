//! 视频放大与插帧节点的编辑规则。只在 CPU 上说明现有控件和连线，
//! 不加载网络、重连输出或修改后端的显存策略。
use crate::graph::*;
use serde_json::Value as V;
use std::sync::LazyLock;

pub const LOAD: &str = "ReCaVSRLoader";
pub const UPSCALE: &str = "ReCaVSRUpscale";
pub const RIFE: &str = "RIFE VFI";

static META: LazyLock<V> = LazyLock::new(|| {
    serde_json::from_str(include_str!("video_sr.json")).expect("固定的放大和插帧控件声明")
});

/// 只认已核对的完整控件布局。原版重存可能省略没有外接线的控件端口。
/// 对陌生版本保留通用编辑器，不补猜缺失参数或覆盖具名数据。
pub fn offline(n: &V) -> Option<&'static V> {
    let v = &n["widgets_values"];
    let class = text(&n["type"]);
    let known = match (class, list(v).len()) {
        (LOAD, 1) => v[0].is_string() || v[0].is_null(),
        (UPSCALE, 9) => {
            v[0].is_number()
                && v[1].is_string()
                && v[2].is_u64()
                && matches!(
                    text(&v[3]),
                    "fixed" | "increment" | "decrement" | "randomize"
                )
                && v[4].is_string()
                && v[5].is_string()
                && v[6].is_boolean()
                && v[7].is_string()
                && v[8].is_number()
        }
        (RIFE, 9) => {
            v[0].is_string()
                && v[1].is_u64()
                && v[2].is_u64()
                && v[3].is_boolean()
                && v[4].is_boolean()
                && v[5].is_number()
                && v[6].is_string()
                && v[7].is_boolean()
                && v[8].is_u64()
        }
        _ => false,
    };
    known.then(|| &META[class])
}

/// 对照上游的互斥输入和解码器要求。已接线的值在运行时才确定，
/// 因此忽略对应的本地默认值。没有输出接线的 RIFE 不会影响视频保存。
pub fn hint(n: &V, keys: &[String], values: &V) -> Option<(&'static str, bool)> {
    let connected = |k: &str| {
        list(&n["inputs"])
            .iter()
            .any(|p| !p["link"].is_null() && (p["name"] == k || p["widget"]["name"] == k))
    };
    let field = |k: &str| {
        if connected(k) {
            return None;
        }
        let i = keys.iter().position(|name| name == k)?;
        Some(if values.is_object() {
            &values[k]
        } else {
            &values[i]
        })
    };
    Some(match text(&n["type"]) {
        LOAD => match field("transformer")
            .and_then(V::as_str)
            .and_then(|s| s.rsplit(['/', '\\']).next())
        {
            Some("prompt.safetensors" | "flashdecoder.safetensors") => {
                ("这是配套文件，请选择主模型", true)
            }
            None | Some("") if !connected("transformer") => ("请在后端安装并选择放大模型", true),
            _ => ("同目录需有 prompt 和 flashdecoder", false),
        },
        UPSCALE => {
            if !connected("model") {
                ("请连接 ReCaVSR 模型", true)
            } else if connected("video") == connected("images") {
                ("视频和图像序列只能连接一项", true)
            } else if field("decoder").is_some_and(|v| v == "vae") && !connected("vae") {
                ("VAE 解码需要连接 Wan 2.2 VAE", true)
            } else if connected("video") {
                ("沿用视频音轨和帧率，忽略 fps", false)
            } else {
                ("图像序列使用 fps，不含音轨", false)
            }
        }
        RIFE => {
            if !connected("frames") {
                ("请连接要插帧的图像序列", true)
            } else if list(&n["outputs"])
                .iter()
                .all(|p| list(&p["links"]).is_empty())
            {
                ("输出未连接，插帧结果不会被使用", true)
            } else if field("ckpt_name").is_some_and(|v| v == "rife426.pth")
                && field("ensemble").is_some_and(|v| v == true)
            {
                ("RIFE 4.26 会忽略 ensemble", true)
            } else if connected("optional_interpolation_states") {
                ("跳帧列表会影响输出帧数", false)
            } else {
                ("输出帧数 = (输入帧数 − 1) × 倍率 + 1", false)
            }
        }
        _ => return None,
    })
}

/// 新建时按原版的普通输入、控件输入顺序排列；已有文档的槽号保持不变。
pub fn supported(class: &str) -> bool {
    matches!(class, LOAD | UPSCALE | RIFE)
}

pub fn fixture(catalog: &V) -> anyhow::Result<()> {
    anyhow::ensure!(
        catalog[RIFE]["python_module"] == "custom_nodes.better_rife_fixture",
        "需要已安装固定版 RIFE 4.9 的隔离服务"
    );
    Ok(())
}

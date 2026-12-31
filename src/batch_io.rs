//! WAS 批量读图、文本保存与调色链。界面只追踪已有连线，不扫描目录、
//! 展开服务端时间模板或预测后端计数器。路径相对后端解析，未必可由本机访问。
use crate::{graph::*, prompt};
use serde_json::Value as V;
use std::collections::HashMap;

pub const LOAD: &str = "Load Image Batch";
pub const SAVE: &str = "Save Text File";
pub const JOIN: &str = "Text Concatenate";
pub const COLOR: &str = "ColorMatchV2";
pub const SCALE: &str = "SesquiLatentUpscale";
pub const PURGE: &str = "LayerUtility: PurgeVRAM V2";

/// 仅为核对过的数组布局补充离线元数据。旧版省略的可选字段只有在
/// 后端给出明确默认值时才由通用控件层补齐，绝不调整现有字段顺序。
pub fn known(n: &V) -> bool {
    let v = &n["widgets_values"];
    let count = list(v).len();
    match text(&n["type"]) {
        LOAD => {
            matches!(count, 8 | 9)
                && v[1].is_number()
                && matches!(
                    text(&v[2]),
                    "increment" | "decrement" | "fixed" | "randomize"
                )
        }
        SAVE => (4..=7).contains(&count) && v[3].is_number(),
        JOIN => count == 2 && v[0].is_string() && v[1].is_string(),
        COLOR | SCALE => count == 3 && v[0].is_string() && v[1].is_number() && v[2].is_boolean(),
        PURGE => count == 2 && v[0].is_boolean() && v[1].is_boolean(),
        _ => false,
    }
}

pub fn height(n: &V, meta: &V) -> f32 {
    let class = text(&n["type"]);
    if !matches!(class, LOAD | SAVE | JOIN | COLOR | SCALE | PURGE) {
        return 0.;
    }
    let rows = prompt::names(n, meta)
        .len()
        .max(list(&n["widgets_values"]).len());
    let ports = list(&n["inputs"])
        .iter()
        .filter(|p| !p["widget"].is_object())
        .count()
        .max(list(&n["outputs"]).len());
    14. + 22. * (rows + ports) as f32
        + if matches!(class, LOAD | SAVE) {
            28.
        } else {
            0.
        }
}

pub struct Binding {
    pub source: usize,
    pub label: String,
    pub detail: String,
}

pub type Bindings = HashMap<(usize, usize), Binding>;

/// 只读执行图的来源规则，同时支持数组和对象连线。子图边界的值依赖实际
/// 实例，无法确定时保留「来自上游」，不可拿本地断线默认值代替。
pub fn bindings(g: &V, catalog: &V) -> Bindings {
    let nodes = list(&g["nodes"]);
    let mut out = HashMap::new();
    if !nodes
        .iter()
        .any(|n| matches!(text(&n["type"]), LOAD | SAVE | crate::multiline::TAGGER))
    {
        return out;
    }
    let resolve = prompt::local_resolver(g, catalog);
    for (idx, n) in nodes.iter().enumerate() {
        if !matches!(text(&n["type"]), LOAD | SAVE | crate::multiline::TAGGER) {
            continue;
        }
        let fields = prompt::names(n, crate::controls::editor_meta(n, catalog));
        for p in list(&n["inputs"]) {
            let name = text(&p["widget"]["name"]);
            if p["link"].is_null()
                || !matches!(
                    name,
                    "path"
                        | "filename_prefix"
                        | "model_file"
                        | "config_file"
                        | "pattern"
                        | "filename_suffix"
                        | "filename_number_padding"
                )
            {
                continue;
            }
            let Some(slot) = fields.iter().position(|k| k == name) else {
                continue;
            };
            let Some((source, index)) = resolve(&p["link"]) else {
                continue;
            };
            let origin = &nodes[source];
            let id = key(&origin["id"]);
            let ty = text(&origin["type"]);
            // 仅展示确定的常量；有外接输入时，即使字符串节点也可能由上游驱动。
            let literal = if index == 0
                && matches!(
                    ty,
                    "PrimitiveString" | "String" | "PrimitiveStringMultiline"
                )
                && !list(&origin["inputs"])
                    .iter()
                    .any(|port| !port["link"].is_null())
            {
                origin["widgets_values"][0].as_str()
            } else {
                None
            };
            let what = literal.unwrap_or_else(|| {
                if ty == LOAD && index == 1 {
                    "批次文件名"
                } else {
                    origin["outputs"][index]["name"].as_str().unwrap_or(ty)
                }
            });
            let label = format!(
                "↗ #{id}  {}",
                what.chars()
                    .take(90)
                    .take_while(|&c| c != '\n')
                    .collect::<String>()
            );
            let detail = format!(
                "点击定位 #{id} · {}\n{}",
                title(origin, &catalog[ty])
                    .chars()
                    .take(96)
                    .collect::<String>(),
                what.chars().take(512).collect::<String>()
            );
            out.insert(
                (idx, slot),
                Binding {
                    source,
                    label,
                    detail,
                },
            );
        }
    }
    out
}

/// 批次计数器、随机数和模板都由服务端处理。只提示确定的规则。
pub fn hint(
    class: &str,
    keys: &[String],
    values: &V,
    inputs: &[V],
) -> Option<(&'static str, bool)> {
    let field = |k: &str| {
        if inputs
            .iter()
            .any(|p| !p["link"].is_null() && (p["name"] == k || p["widget"]["name"] == k))
        {
            return None;
        }
        let i = keys.iter().position(|f| f == k)?;
        Some(if values.is_object() {
            &values[k]
        } else {
            &values[i]
        })
    };
    match class {
        LOAD => Some((
            match field("mode").and_then(V::as_str) {
                Some("single_image") => "单张 · 索引从 0 开始",
                Some("incremental_image") => "顺序 · 按标签计数，末尾回到首张",
                Some("random") => "随机 · 相同种子与文件列表选同一张",
                _ => "读图模式由后端或上游决定",
            },
            false,
        )),
        SAVE => Some(match field("filename_number_padding").and_then(V::as_u64) {
            Some(0) => ("未编号 · 同名文件将被覆盖", true),
            Some(_) => ("自动编号 · 从已有最大编号继续", false),
            None => ("编号方式由上游决定", false),
        }),
        _ => None,
    }
}

/// 文件示例有真实写入副作用，除主程序的环回地址和内置图限制外，
/// 还必须确认服务端安装的是限定输入与输出目录的隔离实现。
pub fn check_fixture(catalog: &V) -> anyhow::Result<()> {
    for class in [LOAD, SAVE, JOIN, COLOR, SCALE, "BCUI_LatentProbe"] {
        anyhow::ensure!(
            catalog[class]["python_module"] == "custom_nodes.better_batch_fixture",
            "需要项目隔离服务中的批量读图测试节点"
        );
    }
    Ok(())
}

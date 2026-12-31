//! KJNodes 多输入端口。inputcount 是可编辑的执行参数，只有按下更新按钮
//! 才改变图的拓扑。读取、保存和编译都不能隐式重建，否则会丢失尚在编辑的连线。
use crate::{graph::*, prompt};
use anyhow::{Context, Result, ensure};
use serde_json::{Value as V, json};
use std::collections::BTreeSet;

pub const BUTTON: &str = "Update inputs";

struct Schema {
    prefix: &'static str,
    kind: &'static str,
    keys: &'static str,
}

/// 仅为核对过上游回调的类添加按钮。普通插件也可能使用名为 inputcount 的整数。
fn schema(class: &str) -> Option<Schema> {
    let (prefix, kind, keys) = match class {
        "JoinStringMulti" => ("string_", "STRING", "inputcount delimiter return_list"),
        "ConditioningMultiCombine" => ("conditioning_", "CONDITIONING", "inputcount operation"),
        "MaskBatchMulti" => ("mask_", "MASK", "inputcount"),
        "ImageBatchMulti" => ("image_", "IMAGE", "inputcount"),
        "ImageAddMulti" => ("image_", "IMAGE", "inputcount blending blend_amount"),
        "CrossFadeImagesMulti" => (
            "image_",
            "IMAGE",
            "inputcount interpolation transitioning_frames",
        ),
        "TransitionImagesMulti" => (
            "image_",
            "IMAGE",
            "inputcount interpolation transition_type transitioning_frames blur_radius reverse device",
        ),
        "ImageConcatMulti" => (
            "image_",
            "IMAGE,MASK",
            "inputcount direction match_image_size",
        ),
        _ => return None,
    };
    Some(Schema { prefix, kind, keys })
}

pub fn multi(class: &str) -> bool {
    schema(class).is_some()
}

/// 原版会在数组尾部存入按钮的 null，有些版本还会为按钮导出一个伪端口。
/// 两者都保留在文件里。按钮不参与控件编辑，编译时另行补入原版的 null 占位。
pub fn names(n: &V, meta: &V) -> Option<Vec<String>> {
    let s = schema(text(&n["type"]))?;
    let mut keys: Vec<String> = prompt::fields(meta)
        .filter(|(_, spec)| prompt::widget(spec))
        .map(|(k, _)| k.clone())
        .collect();
    if keys.is_empty() {
        keys = n["widgets_values_named"]
            .as_object()
            .into_iter()
            .flat_map(|m| m.keys())
            .filter(|k| k.as_str() != BUTTON)
            .cloned()
            .collect();
        if keys.is_empty() {
            keys = s.keys.split_whitespace().map(String::from).collect();
        }
    }
    Some(keys)
}

/// 仅对新节点排序。浏览器先放数据端口再放控件，旧节点的顺序由文件和边表共同决定。
pub fn initialize(n: &mut V) {
    let class = text(&n["type"]);
    let multi = multi(class);
    if !multi && !matches!(class, "ImageResizeKJv2" | "JoinStrings") {
        return;
    }
    let resize = class == "ImageResizeKJv2";
    let concat = class == "ImageConcatMulti";
    let inputs = n["inputs"].as_array_mut().unwrap();
    inputs.sort_by_key(|p| p["widget"].is_object());
    if let Some(p) = inputs
        .iter_mut()
        .find(|p| p["type"] == "COMFY_MATCHTYPE_V3" && p["name"] == "image_1")
        && concat
    {
        p["type"] = json!("IMAGE,MASK");
        n["outputs"][0]["type"] = json!("*");
    }
    if multi {
        n["widgets_values"].as_array_mut().unwrap().push(V::Null);
    }
    // 该版本 keep_proportion 的元数据给出布尔 false，但实际可选值均为字符串。
    // 原版会选第一项 stretch。不能把显式保存的旧值也一并改写。
    if resize && n["widgets_values"][3] == false {
        n["widgets_values"][3] = json!("stretch");
    }
}

/// 画布在缩放前计算最小可见高度。旧版保存的高度可能不足以显示最后一行按钮。
pub fn min_height(n: &V, meta: &V) -> f32 {
    let Some(fields) = names(n, meta) else {
        return 0.;
    };
    let data = list(&n["inputs"])
        .iter()
        .filter(|p| !p["widget"].is_object())
        .count();
    let rows = data.max(list(&n["outputs"]).len()) + fields.len() + 1;
    14. + 22. * rows as f32
}

fn number(name: &str, prefix: &str) -> Option<usize> {
    let part = name.strip_prefix(prefix)?;
    let num = part.parse::<usize>().ok()?;
    (num > 0 && part == num.to_string()).then_some(num)
}

/// 有些旧工作流只在 links 和目标插槽上记录边，未登记完整的输出反向索引。
/// 在临时副本中重建索引以验证目标、边界和唯一性。不能把副本写回，否则
/// 更新一个插槽会顺带改动无关节点。目标引用有冲突时仍拒绝操作。
fn validate(g: &V) -> Result<()> {
    verify_links(g).or_else(|_| repair_outputs(g).map(|_| ()))
}

/// 在副本上增删端口并迁移两种格式的目标下标。仅在成功后交给调用者建立一次撤销点。
/// 不按数组尾部删槽，尾部可能是按钮、其他插件的扩展输入或尚在使用的控件。
pub fn update(g: &V, idx: usize, meta: &V) -> Result<Option<V>> {
    let n = &g["nodes"][idx];
    let class = text(&n["type"]);
    let schema = schema(class).context("该节点没有动态输入")?;
    let keys = names(n, meta).context("缺少输入数量控件")?;
    let index = keys
        .iter()
        .position(|k| k == "inputcount")
        .context("缺少 inputcount")?;
    let count = prompt::value(&n["widgets_values"], index, "inputcount")
        .as_u64()
        .context("输入数量必须为正整数")?;
    let max = prompt::spec(meta, "inputcount")[1]["max"]
        .as_u64()
        .unwrap_or(if class == "ConditioningMultiCombine" {
            20
        } else {
            1000
        })
        .min(1000);
    ensure!((2..=max).contains(&count), "输入数量应在 2 到 {max} 之间");
    let count = count as usize;
    let mut existing = BTreeSet::new();
    let mut detach = Vec::new();
    let mut remap = Vec::new();
    let mut inputs = Vec::new();
    for p in list(&n["inputs"]) {
        if let Some(id) = number(text(&p["name"]), schema.prefix) {
            ensure!(existing.insert(id), "存在重复的动态输入编号 {id}");
            if id > count {
                if !p["link"].is_null() {
                    detach.push(p["link"].clone());
                }
                remap.push(None);
                continue;
            }
        }
        remap.push(Some(inputs.len()));
        inputs.push(p.clone());
    }
    if inputs.len() == remap.len() && existing.len() == count {
        return Ok(None);
    }
    for id in 1..=count {
        if !existing.contains(&id) {
            let mut port =
                json!({"name":format!("{}{id}",schema.prefix),"type":schema.kind,"link":null});
            if !matches!(schema.kind, "CONDITIONING" | "MASK") {
                port["shape"] = json!(7);
            }
            inputs.push(port);
        }
    }
    let mut result = g.clone();
    // 先用旧下标检查两端引用。断线走统一路径，同时清理分线点和子图边界。
    validate(g)?;
    for id in detach {
        disconnect(&mut result, &id);
    }
    for edge in result
        .get_mut("links")
        .and_then(V::as_array_mut)
        .into_iter()
        .flatten()
    {
        if slot(edge, 3) != &n["id"] {
            continue;
        }
        let old = port(edge, 4)?;
        let target = remap
            .get(old)
            .copied()
            .flatten()
            .context("输入端口与边表不一致")?;
        if old != target {
            if edge.is_object() {
                edge["target_slot"] = json!(target);
            } else {
                edge[4] = json!(target);
            }
        }
    }
    crate::routes::floating::remap_slots(&mut result, &n["id"], false, |i| {
        remap.get(i).copied().flatten()
    })?;
    let node = &mut result["nodes"][idx];
    node["inputs"] = V::Array(inputs);
    let height = min_height(node, meta);
    if let Some(h) = node["size"].get_mut(1)
        && num(h) < height
    {
        *h = json!(height);
    }
    validate(&result)?;
    Ok(Some(result))
}

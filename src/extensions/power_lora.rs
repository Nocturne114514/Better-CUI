//! rgthree 的 Power Lora Loader 把 LoRA 存在自绘控件中。后端只声明 model 和 clip，
//! 其余参数由前端按控件顺序传入。不能按静态目录推导，也不能套用 LoraManager 的标签。
use crate::{
    graph::{list, text},
    prompt,
};
use anyhow::{Context, Result, ensure};
use serde_json::{Value as V, json};

mod editor;
pub(crate) use editor::editor;

pub const CLASS: &str = "Power Lora Loader (rgthree)";
const HEADER: &str = "PowerLoraLoaderHeaderWidget";
const BUTTON: &str = "➕ Add Lora";
const MODE: &str = "Show Strengths";
const SINGLE: &str = "Single Strength";
const DUAL: &str = "Separate Model & Clip";

fn schema(meta: &V) -> bool {
    prompt::fields(meta).count() == 2
        && prompt::spec(meta, "model")[0] == "MODEL"
        && prompt::spec(meta, "clip")[0] == "CLIP"
        && matches!(list(&meta["output"]), [a, b] if a == "MODEL" && b == "CLIP")
}

pub fn initialize(n: &mut V, meta: &V) {
    if n["type"] == CLASS && schema(meta) {
        n["widgets_values"] = json!([{}, {"type":HEADER}, {}, ""]);
        n["properties"][MODE] = json!(SINGLE);
        n["properties"]["Match"] = json!("");
        n["size"] = json!([355, 160]);
    }
}

fn row_key(name: &str) -> bool {
    name.strip_prefix("lora_").is_some_and(|s| {
        !s.is_empty() && !s.starts_with('0') && s.bytes().all(|c| c.is_ascii_digit())
    })
}

fn check_row(row: &V) -> Result<()> {
    ensure!(
        row["on"].is_boolean()
            && row
                .get("lora")
                .is_some_and(|v| v.is_string() || v.is_null())
            && row["strength"].is_number()
            && (row["strengthTwo"].is_number() || row["strengthTwo"].is_null()),
        "LoRA 条目的开关、名称或权重格式不兼容"
    );
    Ok(())
}

/// 只保留真实行的原数组下标。旧版文件可能省略头部、分隔符或添加按钮。
/// 即使禁用，条目也必须保留位置，防止后续权重错配。
pub struct Layout {
    pub rows: Vec<usize>,
    pub dual: bool,
    header: Option<usize>,
    button: bool,
}

impl Layout {
    pub fn read(n: &V, meta: &V) -> Result<Self> {
        ensure!(
            n["type"] == CLASS
                && (meta.is_null() || schema(meta))
                && n["properties"]["better_cui_api_placeholder"] != true
                && (n["properties"].is_object() || n["properties"].is_null()),
            "请核对 rgthree 的节点目录或重新导入 API"
        );
        let mut model = false;
        let mut clip = false;
        for p in list(&n["inputs"]) {
            match text(&p["name"]) {
                "model" if !model && p["type"] == "MODEL" => model = true,
                "clip" if !clip && p["type"] == "CLIP" => clip = true,
                _ => anyhow::bail!("Power Lora Loader 输入端口不兼容"),
            }
        }
        let outputs = list(&n["outputs"]);
        ensure!(
            outputs.is_empty()
                || matches!(outputs, [a,b] if a["type"]=="MODEL" && b["type"]=="CLIP"),
            "Power Lora Loader 输出端口不兼容"
        );
        let dual = match n["properties"].get(MODE) {
            None => false,
            Some(mode) if mode == SINGLE => false,
            Some(mode) if mode == DUAL => true,
            _ => anyhow::bail!("无法识别 LoRA 权重模式"),
        };
        let values = n["widgets_values"]
            .as_array()
            .context("缺少 LoRA 控件数组")?;
        let mut rows = vec![];
        let mut header = None;
        let mut button = false;
        for (i, v) in values.iter().enumerate() {
            if v.get("lora").is_some() {
                check_row(v).with_context(|| format!("第 {} 个控件无效", i + 1))?;
                rows.push(i);
            } else if v["type"] == HEADER && header.is_none() && rows.is_empty() {
                header = Some(i);
            } else if v == "" && i + 1 == values.len() {
                button = true;
            } else {
                ensure!(
                    v.is_null() || v.as_object().is_some_and(|o| o.is_empty()),
                    "无法识别第 {} 个 LoRA 控件，请核对插件版本",
                    i + 1
                );
            }
        }
        // 具名副本可有插件自带的其他信息，不允许丢掉只存在于具名表中的 LoRA。
        if !n["widgets_values_named"].is_null() {
            let named = n["widgets_values_named"]
                .as_object()
                .context("具名控件表格式不兼容")?;
            let mut counts = std::collections::HashMap::new();
            for (name, item) in named.iter().filter(|(k, _)| k.starts_with("lora_")) {
                ensure!(row_key(name), "无法识别具名 LoRA 条目");
                *counts.entry(item).or_insert(0_usize) += 1;
            }
            if !counts.is_empty() {
                // 两次保存可能按不同键序写入对象。比较条目及其重复次数，避免覆盖具名表中的扩展字段。
                for &i in &rows {
                    let count = counts
                        .get_mut(&values[i])
                        .context("LoRA 数组与具名条目不一致")?;
                    *count -= 1;
                    if *count == 0 {
                        counts.remove(&values[i]);
                    }
                }
                ensure!(counts.is_empty(), "具名表中存在额外 LoRA 条目");
            }
        }
        Ok(Self {
            rows,
            dual,
            header,
            button,
        })
    }
}

/// 在提交副本中调整第二权重。文件可能保留单权重模式之前的旧值，不能把它送给 CLIP。
pub fn serialize(n: &V, meta: &V) -> Result<V> {
    let layout = Layout::read(n, meta)?;
    let values = &n["widgets_values"];
    let mut input = json!({});
    if let Some(i) = layout.header {
        input[HEADER] = values[i].clone();
    }
    for (pos, i) in layout.rows.into_iter().enumerate() {
        let mut row = values[i].clone();
        ensure!(
            row["on"] != true || !text(&row["lora"]).trim().is_empty(),
            "第 {} 个启用的 LoRA 没有文件名",
            pos + 1
        );
        if layout.dual {
            if row["strengthTwo"].is_null() {
                row["strengthTwo"] = json!(1);
            }
        } else {
            row.as_object_mut().unwrap().remove("strengthTwo");
        }
        input[format!("lora_{}", pos + 1)] = row;
    }
    if layout.button {
        input[BUTTON] = json!("");
    }
    Ok(input)
}

/// API 没有 Show Strengths 属性。Python 按字典顺序加载，不能按编号或文件名排序。
/// 混合单、双权重时，缺省的 CLIP 值沿用模型权重，与后端收到原 API 时一致。
pub fn restore(n: &mut V, meta: &V, input: &V) -> Result<()> {
    ensure!(schema(meta), "请核对 Power Lora Loader 的后端目录");
    let mut rows = vec![];
    let mut dual = false;
    for (k, v) in input.as_object().context("LoRA 输入不是对象")? {
        match k.as_str() {
            "model" | "clip" if v.is_array() => (),
            HEADER if v["type"] == HEADER => (),
            BUTTON if v == "" => (),
            name if row_key(name) => {
                check_row(v).with_context(|| format!("无效的 {name}"))?;
                dual |= v["strengthTwo"].is_number();
                rows.push(v.clone());
            }
            _ => anyhow::bail!("无法识别 LoRA 输入 {k}，请核对插件版本"),
        }
    }
    let mut values = vec![];
    if let Some(header) = input.get(HEADER) {
        values.extend([json!({}), header.clone()]);
    }
    if dual {
        for row in &mut rows {
            if row["strengthTwo"].is_null() {
                row["strengthTwo"] = row["strength"].clone();
            }
        }
        n["properties"][MODE] = json!(DUAL);
    }
    values.extend(rows);
    if let Some(button) = input.get(BUTTON) {
        values.extend([json!({}), button.clone()]);
    }
    n["widgets_values"] = V::Array(values);
    Ok(())
}

/// 只有实际修改列表才同步具名副本。切换节点模式或仅查看面板都保留原始文件。
pub fn changed(before: &V, n: &mut V, meta: &V) -> Result<()> {
    if n["type"] != CLASS
        || (before["widgets_values"] == n["widgets_values"]
            && before["properties"][MODE] == n["properties"][MODE])
    {
        return Ok(());
    }
    Layout::read(before, meta)?;
    if let Some(named) = n.get_mut("widgets_values_named").and_then(V::as_object_mut) {
        named.retain(|k, _| !row_key(k));
    }
    let layout = Layout::read(n, meta)?;
    if n["widgets_values_named"].is_object() {
        for (pos, i) in layout.rows.into_iter().enumerate() {
            n["widgets_values_named"][format!("lora_{}", pos + 1)] = n["widgets_values"][i].clone();
        }
    }
    Ok(())
}

//! 模型库只读取已选 ComfyUI 服务的模型目录和预览。模型权重始终留在
//! 后端；卡片保存服务端相对路径，不能把 Windows 客户端路径拼入执行图。
pub(crate) mod completion;
mod library;
pub(crate) mod paths;
pub(crate) mod stack;
pub mod triggers;
use crate::{backend, extensions, graph::*, prompt};
use anyhow::{Context, Result, ensure};
pub use library::Library;
use serde_json::Value as V;
use std::collections::HashSet;
use url::Url;

/// 每个分类的默认创建类型放在最前面。同一类文件可对应多个加载节点，
/// 例如 LoRA 可以只改模型、同时改 CLIP 或追加到 Manager 列表。
pub struct Kind {
    pub label: &'static str,
    pub folder: &'static str,
    pub loaders: &'static [(&'static str, &'static str)],
}
pub const KINDS: &[Kind] = &[
    Kind {
        label: "LoRA",
        folder: "loras",
        loaders: &[
            ("LoraLoader", "lora_name"),
            ("LoraLoaderModelOnly", "lora_name"),
            (extensions::LOADER, "loras"),
            (extensions::STACKER, "loras"),
        ],
    },
    Kind {
        label: "主模型",
        folder: "checkpoints",
        loaders: &[
            ("CheckpointLoaderSimple", "ckpt_name"),
            ("CheckpointLoader", "ckpt_name"),
        ],
    },
    Kind {
        label: "扩散模型",
        folder: "diffusion_models",
        loaders: &[
            ("UNETLoader", "unet_name"),
            ("UnetLoaderGGUF", "unet_name"),
            ("UnetLoaderGGUFAdvanced", "unet_name"),
        ],
    },
    Kind {
        label: "文本编码器",
        folder: "text_encoders",
        loaders: &[
            ("CLIPLoader", "clip_name"),
            ("DualCLIPLoader", "clip_name1"),
            ("DualCLIPLoader", "clip_name2"),
            ("TripleCLIPLoader", "clip_name1"),
            ("TripleCLIPLoader", "clip_name2"),
            ("TripleCLIPLoader", "clip_name3"),
            ("CLIPLoaderGGUF", "clip_name"),
        ],
    },
    Kind {
        label: "VAE",
        folder: "vae",
        loaders: &[("VAELoader", "vae_name")],
    },
    Kind {
        label: "ControlNet",
        folder: "controlnet",
        loaders: &[("ControlNetLoader", "control_net_name")],
    },
    Kind {
        label: "放大模型",
        folder: "upscale_models",
        loaders: &[("UpscaleModelLoader", "model_name")],
    },
    Kind {
        label: "视觉编码器",
        folder: "clip_vision",
        loaders: &[("CLIPVisionLoader", "clip_name")],
    },
    Kind {
        label: "ReCaVSR 视频放大",
        folder: "recavsr",
        loaders: &[(crate::video_sr::LOAD, "transformer")],
    },
];

pub fn target(n: &V) -> Option<(usize, usize)> {
    KINDS.iter().enumerate().find_map(|(i, k)| {
        k.loaders
            .iter()
            .position(|&(class, _)| n["type"] == class)
            .map(|j| (i, j))
    })
}
#[derive(Clone, Debug)]
pub struct Model {
    pub name: String,
    preview: Option<usize>,
    size: Option<u64>,
    modified: f64,
    search: String,
    ambiguous: bool,
}

/// 只把后端返回的相对路径作为独立的 URL 段传递。路径中的 #、空格和 %
/// 均属于真实文件名，保持节点参数原样并由 URL 库单独转义预览请求。
fn relative(s: &str) -> bool {
    !s.is_empty()
        && !s.contains([':', '\0'])
        && s.split(['/', '\\'])
            .all(|part| !matches!(part, "" | "." | ".."))
}
fn stem(name: &str) -> String {
    let n = name.replace('\\', "/");
    if let Some((s, ext)) = n.rsplit_once('.')
        && matches!(
            ext.to_ascii_lowercase().as_str(),
            "safetensors" | "ckpt" | "pt" | "pth" | "bin" | "sft" | "gguf"
        )
    {
        s.to_owned()
    } else {
        n
    }
}
/// Manager 的短名忽略目录、扩展名和大小写。普通加载器仍按后端完整路径匹配。
fn short(name: &str) -> String {
    stem(name)
        .rsplit('/')
        .next()
        .unwrap_or_default()
        .to_lowercase()
}

/// 两批分别唯一的名字合并后可能重名。不能重排卡片或重建已有条目，
/// 缩略图、鼠标拖动与当前选择均持有先前的下标。已折叠的多根重名也须保留。
fn mark_collisions(entries: &mut [Model]) {
    let mut first = std::collections::HashMap::new();
    for i in 0..entries.len() {
        if let Some(j) = first.insert(short(&entries[i].name), i) {
            entries[i].ambiguous = true;
            entries[j].ambiguous = true;
        }
    }
}
fn parse_entries(data: &V) -> Result<Vec<Model>> {
    let mut seen = std::collections::HashMap::<String, usize>::new();
    let mut entries: Vec<Model> = vec![];
    for item in data.as_array().context("模型列表不是数组")? {
        let Some(name) = item.as_str().or(item["name"].as_str()) else {
            continue;
        };
        if !relative(name) {
            continue;
        }
        let normalized = name.replace('\\', "/");
        // 原生 COMBO 无法区分两个根目录下完全相同的相对路径，遵循首项优先。
        if let Some(&index) = seen.get(&normalized) {
            entries[index].ambiguous = true;
            continue;
        }
        seen.insert(normalized.clone(), entries.len());
        entries.push(Model {
            name: name.into(),
            preview: item["pathIndex"].as_u64().map(|v| v as usize),
            size: item["size"].as_u64(),
            modified: item["modified"].as_f64().unwrap_or(0.),
            search: normalized.to_lowercase(),
            ambiguous: false,
        });
    }
    mark_collisions(&mut entries);
    Ok(entries)
}
fn fetch(base: &str, kind: usize) -> Result<Vec<Model>> {
    let folder = KINDS[kind].folder;
    let agent = backend::http();
    let data = match backend::get(&agent, &format!("{base}/experiment/models/{folder}")) {
        Err(e)
            if matches!(
                e.downcast_ref::<ureq::Error>(),
                Some(ureq::Error::StatusCode(404 | 405))
            ) =>
        {
            backend::get(&agent, &format!("{base}/models/{folder}"))?
        }
        result => result?,
    };
    parse_entries(&data)
}
fn preview_url(base: &str, kind: usize, m: &Model) -> Result<Url> {
    let index = m.preview.context("后端未提供预览路径")?;
    let mut url = Url::parse(&format!(
        "{base}/experiment/models/preview/{}/{index}",
        KINDS[kind].folder
    ))?;
    ensure!(relative(&m.name), "无效模型名");
    url.path_segments_mut()
        .map_err(|_| anyhow::anyhow!("无效服务地址"))?
        .extend(m.name.split(['/', '\\']));
    Ok(url)
}
fn thumbnail(agent: &ureq::Agent, base: &str, kind: usize, m: &Model) -> Result<egui::ColorImage> {
    let url = preview_url(base, kind, m)?;
    let data = agent
        .get(url.as_str())
        .call()?
        .body_mut()
        .with_config()
        .limit(8 << 20)
        .read_to_vec()?;
    Ok(backend::decode_scaled(&data, 224)?.0)
}

fn accepted<'a>(meta: &'a V, field: &str, model: &Model) -> Result<&'a V> {
    let options = prompt::options(prompt::spec(meta, field));
    options
        .iter()
        .find(|v| v.as_str() == Some(&model.name))
        .or_else(|| {
            let normalized = model.name.replace('\\', "/");
            options
                .iter()
                .find(|v| text(v).replace('\\', "/") == normalized)
        })
        .context("该加载器不接受此文件，请检查分类或刷新目录")
}

/// 子图提升后的模型控件在父实例上生效。仅允许修改明确选中的实例，
/// 拒绝穿透普通上游、共享给多个内部参数的端口和已连接的父图输入。
pub fn instance_update(
    g: &V,
    n: &V,
    instance: &V,
    meta: &V,
    field: &str,
    model: &Model,
) -> Result<V> {
    ensure!(
        instance["type"] == g["id"] && !g["inputNode"]["id"].is_null(),
        "请从对应父图实例进入子图"
    );
    ensure!(
        !extensions::lora_list(text(&n["type"])),
        "无法写入外部 LoRA 列表"
    );
    let (i, input) = list(&n["inputs"])
        .iter()
        .enumerate()
        .find(|(_, p)| p["name"] == field)
        .context("找不到模型输入")?;
    let edge = list(&g["links"])
        .iter()
        .find(|l| {
            slot(l, 0) == &input["link"]
                && slot(l, 1) == &g["inputNode"]["id"]
                && slot(l, 3) == &n["id"]
                && slot(l, 4).as_u64() == Some(i as u64)
        })
        .context("模型来自其他节点，请在上游修改")?;
    let k = port(edge, 2)?;
    let def = &g["inputs"][k];
    ensure!(
        list(&def["linkIds"]) == [input["link"].clone()],
        "多个参数共用此端口，请在父图直接修改"
    );
    let name = def["name"].as_str().context("缺少提升参数名称")?;
    let pin = list(&instance["inputs"]).iter().find(|p| p["name"] == name);
    let widget = pin
        .and_then(|p| p["widget"]["name"].as_str())
        .unwrap_or(name);
    ensure!(
        matches!(
            prompt::boundary_input(g, instance, k),
            prompt::Boundary::Value(_)
        ),
        "父图端口已连线，请在上游修改"
    );
    let keys = prompt::instance_names(g, instance);
    let idx = keys
        .iter()
        .position(|k| k == widget)
        .context("无法定位父图控件")?;
    let value = accepted(meta, field, model)?;
    let mut changed = instance.clone();
    let values = &mut changed["widgets_values"];
    if values.is_object() {
        values[widget] = value.clone();
    } else {
        *values.get_mut(idx).context("父图控件索引异常")? = value.clone();
    }
    if changed["widgets_values_named"].is_object() {
        changed["widgets_values_named"][widget] = value.clone();
    }
    ensure!(
        matches!(prompt::boundary_input(g,&changed,k),prompt::Boundary::Value(Some(v)) if v==*value),
        "模型参数回读不一致"
    );
    Ok(changed)
}

/// 只生成候选节点，由 App 在全部检查通过后提交一次历史记录。
/// 新建节点必须使用服务端实际声明的默认值，已存在的连线和扩展字段原样保留。
pub fn assign(
    old: Option<&V>,
    catalog: &V,
    kind: usize,
    loader: usize,
    model: &Model,
    at: [f32; 2],
) -> Result<V> {
    let &(class, field) = KINDS
        .get(kind)
        .and_then(|k| k.loaders.get(loader))
        .context("未知加载器")?;
    let meta = &catalog[class];
    ensure!(meta.is_object(), "请先连接后端并检查 {class} 是否已安装");
    let mut n = old
        .cloned()
        .unwrap_or_else(|| prompt::create(class, meta, at));
    ensure!(n["type"] == class, "所选节点不匹配");
    ensure!(
        !list(&n["inputs"]).iter().any(|p| !p["link"].is_null()
            && (p["name"] == field || (extensions::lora_list(class) && p["name"] == "text"))),
        "该参数已由上游提供，请先断开连线"
    );
    if extensions::lora_list(class) {
        ensure!(
            !model.ambiguous,
            "模型库中有同名文件，LoRA Manager 可能按短名称加载，请使用原生加载器"
        );
        extensions::append_lora(&mut n, &stem(&model.name))?;
    } else {
        let fields = prompt::names(&n, meta);
        let i = fields
            .iter()
            .position(|k| k == field)
            .context("节点没有对应的模型参数")?;
        let value = accepted(meta, field, model)?;
        let mut values = n["widgets_values"].clone();
        if values.is_object() {
            values[field] = value.clone();
        } else {
            *values.get_mut(i).context("模型控件位置无效")? = value.clone();
        }
        n["widgets_values"] = values;
    }
    // 尽量不改写本次操作以外的具名缓存，尤其是插件额外插入的隐藏控件。
    if n["widgets_values_named"].is_object() {
        for (i, key) in prompt::names(&n, meta).iter().enumerate() {
            if key == field || extensions::lora_list(class) && key == "text" {
                let v = &n["widgets_values"];
                n["widgets_values_named"][key] = if v.is_array() {
                    v[i].clone()
                } else {
                    v[key].clone()
                };
            }
        }
    }
    Ok(n)
}

/// --audit --check 仅在内存副本里试用后端实际声明的第一个可替换选项。
/// 没有可用选项与编辑失败单独计数。不会向服务发送节点内容或读取权重。
#[derive(Default)]
pub struct Audit {
    files: usize,
    targets: usize,
    changed: usize,
    unavailable: usize,
    rejected: usize,
    via_parent: usize,
}
impl Audit {
    pub fn check(&mut self, doc: &V, catalog: &V) -> Result<()> {
        let before = self.targets;
        for (g, n) in std::iter::once(doc)
            .chain(subgraphs(doc))
            .flat_map(|g| list(&g["nodes"]).iter().map(move |n| (g, n)))
        {
            let Some((kind, loader)) = target(n) else {
                continue;
            };
            self.targets += 1;
            let (class, field) = KINDS[kind].loaders[loader];
            let lm = extensions::lora_list(class);
            let meta = &catalog[class];
            // Manager 的选项由模型库提供。只复用原生节点已声明的文件，无额外网络访问。
            let spec = if lm {
                prompt::spec(&catalog["LoraLoader"], "lora_name")
            } else {
                prompt::spec(meta, field)
            };
            let fields = prompt::names(n, meta);
            let Some(index) = fields
                .iter()
                .position(|k| k == field)
                .filter(|_| meta.is_object())
            else {
                self.unavailable += 1;
                continue;
            };
            let values = &n["widgets_values"];
            let old = if values.is_object() {
                &values[field]
            } else {
                &values[index]
            };
            let Some(choice) = prompt::options(spec)
                .iter()
                .find(|v| *v != old && relative(text(v)))
            else {
                self.unavailable += 1;
                continue;
            };
            let entry = parse_entries(&V::Array(vec![choice.clone()]))?.remove(0);
            let Ok(mut updated) = assign(Some(n), catalog, kind, loader, &entry, [0., 0.]) else {
                let mut parents = std::iter::once(doc)
                    .chain(subgraphs(doc))
                    .flat_map(|p| list(&p["nodes"]))
                    .filter(|p| p["type"] == g["id"]);
                if let Some(parent) = parents.next()
                    && parents.next().is_none()
                    && let Ok(updated) = instance_update(g, n, parent, meta, field, &entry)
                {
                    ensure!(
                        updated["inputs"] == parent["inputs"]
                            && updated["outputs"] == parent["outputs"],
                        "实例连线发生变化"
                    );
                    self.changed += 1;
                    self.via_parent += 1;
                } else {
                    self.rejected += 1;
                }
                continue;
            };
            let changed = &updated["widgets_values"];
            let actual = if changed.is_object() {
                &changed[field]
            } else {
                &changed[index]
            };
            if lm {
                ensure!(
                    list(actual).len() == list(old).len() + 1
                        && list(actual).starts_with(list(old))
                        && actual[list(old).len()]["name"] == stem(text(choice)),
                    "追加 LoRA 未保留原条目"
                );
            } else {
                ensure!(actual == choice, "模型替换值与目录不符");
            }
            // 还原允许变更的字段后，剩余内容必须逐值一致，包括接线和扩展参数。
            for (i, k) in fields.iter().enumerate() {
                if k != field && !(lm && k == "text") {
                    continue;
                }
                let value = if values.is_object() {
                    &values[k]
                } else {
                    &values[i]
                };
                if values.is_object() {
                    updated["widgets_values"][k] = value.clone();
                } else {
                    updated["widgets_values"][i] = value.clone();
                }
                if let Some(map) = updated
                    .get_mut("widgets_values_named")
                    .and_then(V::as_object_mut)
                {
                    if let Some(old) = n["widgets_values_named"].get(k) {
                        map.insert(k.clone(), old.clone());
                    } else {
                        map.remove(k);
                    }
                }
            }
            ensure!(updated == *n, "模型替换改动了无关字段");
            self.changed += 1;
        }
        self.files += usize::from(self.targets > before);
        Ok(())
    }
    pub fn report(&self) {
        println!(
            "model_audit files={} bindings={} changed={} unavailable={} rejected={} via_parent={}",
            self.files,
            self.targets,
            self.changed,
            self.unavailable,
            self.rejected,
            self.via_parent
        );
    }
}

#[cfg(test)]
mod video_sr_model_tests {
    use super::*;
    use serde_json::json;

    /// 模型侧栏使用后端完整相对路径。重名子目录不能替换错，引用端口不能被改写。
    #[test]
    fn video_sr_model_assignment() -> Result<()> {
        let class = crate::video_sr::LOAD;
        let choices = json!(["a/transformer.safetensors", "b/transformer.safetensors"]);
        let mut catalog =
            json!({class:{"input":{"required":{"transformer":["COMBO",{"options":[]}]}}}});
        let old = prompt::create(class, &catalog[class], [0., 0.]);
        assert!(old["widgets_values"][0].is_null());
        catalog[class]["input"]["required"]["transformer"][1]["options"] = choices.clone();
        let options = parse_entries(&choices)?;
        let (kind, loader) = target(&old).unwrap();
        assert_eq!(KINDS[kind].folder, "recavsr");
        let mut n = assign(Some(&old), &catalog, kind, loader, &options[1], [0., 0.])?;
        assert_eq!(n["widgets_values"][0], choices[1]);
        n["inputs"][0]["link"] = json!(77);
        assert!(assign(Some(&n), &catalog, kind, loader, &options[0], [0., 0.]).is_err());
        Ok(())
    }
}

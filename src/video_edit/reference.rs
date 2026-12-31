//! 每份可编辑预览记录生成它的执行分支。节点 ID 可以被重用，画布里的当前参数也
//! 可能是后改的，因此不能靠其中任何一个判断某条旧视频是不是当前编辑器的原片。
use crate::graph::*;
use serde_json::Value as V;
use std::{
    collections::{BTreeMap, HashMap},
    hash::{DefaultHasher, Hash, Hasher},
};

/// 身份包含完整实例编号、输出插槽和全部可解析的上游参数。画布位置、标题和
/// 其余分支不参与；移节点能复用结果，改时间、文件名或接到另一路会失效。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Key(u64, u64);

#[derive(Clone, Copy, Debug)]
pub(crate) struct Tag {
    output: u64,
    full_input: Option<Key>,
}

#[derive(Default)]
pub(crate) struct Tags(BTreeMap<String, Tag>);

#[derive(Clone)]
pub(crate) struct Need {
    pub key: Key,
    pub id: String,
    pub filename: Option<String>,
    pub single: bool,
}

fn edge(v: &V) -> Option<(&str, u64)> {
    let [id, slot] = list(v) else {
        return None;
    };
    Some((id.as_str()?, slot.as_u64()?))
}

struct Dependencies<'a> {
    api: &'a V,
    memo: HashMap<&'a str, Option<u64>>,
}

impl<'a> Dependencies<'a> {
    fn new(api: &'a V) -> Self {
        Self {
            api,
            memo: HashMap::new(),
        }
    }
    /// 仅在进程中比较。先登记正在访问的节点，遇到循环或不完整引用直接拒绝复用。
    /// 每个依赖只计算一次，避免大量汇合边造成重复遍历。
    fn digest(&mut self, id: &str, depth: usize) -> Option<u64> {
        if depth > 128 {
            return None;
        }
        if let Some(result) = self.memo.get(id) {
            return *result;
        }
        let (key, n) = self.api.as_object()?.get_key_value(id)?;
        self.memo.insert(key, None);
        let mut h = DefaultHasher::new();
        key.hash(&mut h);
        n["class_type"].as_str()?.hash(&mut h);
        // JSON 对象从历史重开后字段顺序可能改变。只排序字段名，不保存参数副本。
        let mut fields: Vec<_> = n["inputs"].as_object()?.iter().collect();
        fields.sort_unstable_by_key(|p| p.0);
        for (name, value) in fields {
            name.hash(&mut h);
            // ComfyUI 校验 FLOAT 输入时会将画布的整数改成浮点数，历史中的
            // fps=2.0 与请求的 fps=2 表示同一参数。只归一化可精确表示的
            // 整数，绝不把大种子转为 f64，否则相邻的两个种子可能误命中。
            if value.is_f64()
                && let Some(x) = value.as_f64()
                && x.fract() == 0.
                && x.abs() <= 9_007_199_254_740_991.
            {
                V::from(x as i64).hash(&mut h);
            } else {
                value.hash(&mut h);
            }
            if let Some((parent, _)) = edge(value) {
                self.digest(parent, depth + 1)?.hash(&mut h);
            }
        }
        let result = h.finish();
        self.memo.insert(key, Some(result));
        Some(result)
    }
    fn input(&mut self, id: &str) -> Option<Key> {
        let (src, port) = edge(&self.api[id]["inputs"]["video"])?;
        Some(Key(self.digest(src, 0)?, port))
    }
    fn tag(&mut self, id: &str) -> Option<Tag> {
        let n = &self.api[id];
        let output = self.digest(id, 0)?;
        // 只有执行请求中的实际值才能证明这个输出没剪过。未知结构一律不猜测。
        let passthrough = passthrough(n);
        Some(Tag {
            output,
            full_input: if passthrough { self.input(id) } else { None },
        })
    }
}

pub fn passthrough(n: &V) -> bool {
    match text(&n["class_type"]) {
        super::TRIM => ["start_time", "duration"]
            .iter()
            .all(|k| n["inputs"]["trim"]["trim"][k].as_f64() == Some(0.)),
        super::CROP => ["width", "height"]
            .iter()
            .all(|k| n["inputs"]["crop"]["crop"][k].as_f64() == Some(0.)),
        _ => false,
    }
}
impl Tag {
    pub fn passthrough(self) -> bool {
        self.full_input.is_some()
    }
}

/// 任务归属随 Gallery 一起换页。记录来源和摘要，不持有原图或草稿。
pub(crate) struct Request {
    pub seq: u64,
    pub id: String,
    pub need: Need,
    pub received: bool,
}

impl Tags {
    /// 仅对实际返回视频的节点建立凭据，不把历史执行图和用户文本带进媒体缓存。
    pub fn read(api: &V, history: &V) -> Self {
        let mut deps = Dependencies::new(api);
        let mut tags = BTreeMap::new();
        for (id, out) in history["outputs"].as_object().into_iter().flatten() {
            if ["images", "videos", "gifs"].iter().any(|k| {
                list(&out[k]).iter().any(|d| {
                    matches!(
                        crate::media::extension(text(&d["filename"])),
                        Some("mp4" | "m4v" | "webm" | "mov" | "mkv" | "avi")
                    )
                })
            }) && let Some(tag) = deps.tag(id)
            {
                tags.insert(id.clone(), tag);
            }
        }
        Self(tags)
    }
    pub fn take(&mut self, id: &str) -> Option<Tag> {
        self.0.remove(id)
    }
    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }
}

impl Need {
    /// 使用编译器解析跨子图、Reroute、旁路和 Set/Get。跳过动态提示词抽取和
    /// 时间戳替换，打开编辑页不会抽签或改变种子。动态分支若不匹配需显式重新生成。
    pub fn resolve(doc: &V, catalog: &V, id: &str) -> Option<Self> {
        let api = crate::prompt::branch_inputs(doc, catalog, &[id.to_string()]).ok()?;
        Self::from_api(&api, catalog, id)
    }
    pub fn from_api(api: &V, catalog: &V, id: &str) -> Option<Self> {
        let (src, port) = edge(&api[id]["inputs"]["video"])?;
        let key = Dependencies::new(api).input(id)?;
        let class = text(&api[src]["class_type"]);
        let outputs = list(&catalog[class]["output"]);
        let single = outputs.get(usize::try_from(port).ok()?)? == "VIDEO"
            && outputs.iter().filter(|v| **v == "VIDEO").count() == 1;
        let filename = (class == "LoadVideo" && single)
            .then(|| api[src]["inputs"]["file"].as_str())
            .flatten()
            .filter(|s| !s.is_empty())
            .map(str::to_owned);
        Some(Self {
            key,
            id: src.to_owned(),
            single,
            filename,
        })
    }
    pub fn direct(&self, tag: Tag) -> bool {
        self.single && tag.output == self.key.0
    }
    pub fn full(&self, tag: Tag) -> bool {
        tag.full_input == Some(self.key)
    }
}

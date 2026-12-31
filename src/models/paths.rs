//! 模型路径体检。对比工作流保存的本地控件和该加载器实际声明的选项。
//! 不遍历磁盘，不根据客户端系统改写分隔符，也不把同名文件视为同一权重。
use super::*;
use crate::{controls, subgraph::bindings};
use serde_json::json;

#[derive(Debug, PartialEq, Eq, Clone, Copy)]
pub(crate) enum State {
    Separator,
    Moved,
    Ambiguous,
    Missing,
    Empty,
    Conflict,
}

impl State {
    pub fn label(self) -> &'static str {
        match self {
            Self::Separator => "分隔符不同",
            Self::Moved => "同名候选",
            Self::Ambiguous => "多个同名文件",
            Self::Missing => "无同名项",
            Self::Empty => "目录无选项",
            Self::Conflict => "控件记录冲突",
        }
    }

    pub fn editable(self) -> bool {
        !matches!(self, Self::Empty | Self::Conflict)
    }
}

/// scope 只区分主图和共享定义。提升控件属于保存值的父节点，如果多个实例
/// 都引用同一份内部模板，不应把内部参数重复修改多次。
#[derive(Debug, PartialEq, Clone)]
pub(crate) struct Problem {
    pub scope: Option<usize>,
    pub node: usize,
    pub id: V,
    pub class: String,
    pub field: String,
    pub key: String,
    index: usize,
    pub old: String,
    pub state: State,
    pub suggested: Option<String>,
    pub mode: i64,
    pub promoted: bool,
}
impl Problem {
    pub fn spec<'a>(&self, cat: &'a V) -> &'a V {
        prompt::spec(&cat[&self.class], &self.field)
    }
}

#[derive(Default)]
pub(crate) struct Report {
    pub rows: Vec<Problem>,
    pub matched: usize,
    pub connected: usize,
    pub skipped: usize,
}

/// 只给出精确文件名（含扩展名、大小写）唯一的建议。同一目录路径仅分隔符
/// 不同时优先建议该项。保留后端原始字符串，绝不拼接推测的新路径。
fn classify(old: &str, spec: &V) -> Option<(State, Option<String>)> {
    let options = prompt::options(spec);
    if options.is_empty() {
        return Some((State::Empty, None));
    }
    if options.iter().any(|v| v.as_str() == Some(old)) {
        return None;
    }
    let leaf = old.rsplit(['/', '\\']).next()?;
    let mut found = None;
    let mut ambiguous = false;
    for name in options.iter().filter_map(V::as_str) {
        if name.rsplit(['/', '\\']).next() != Some(leaf) || !relative(name) {
            continue;
        }
        if relative(old) && name.replace('\\', "/") == old.replace('\\', "/") {
            return Some((State::Separator, Some(name.into())));
        }
        if found.is_some_and(|prev| prev != name) {
            ambiguous = true;
        }
        found = Some(name);
    }
    Some(if ambiguous {
        (State::Ambiguous, None)
    } else if let Some(name) = found {
        (State::Moved, Some(name.into()))
    } else {
        (State::Missing, None)
    })
}

fn supported(class: &str, field: &str) -> bool {
    !extensions::lora_list(class) && KINDS.iter().any(|k| k.loaders.contains(&(class, field)))
}

impl Report {
    /// 权重列表来自 /object_info 或明确打开的快照。LoRA Manager 依赖自己的
    /// 索引和短名协议，不能套用原生文件列表来判定缺失。
    pub fn scan(doc: &V, cat: &V) -> Self {
        let mut report = Self::default();
        let defs = subgraphs(doc);
        for scope in std::iter::once(None).chain((0..defs.len()).map(Some)) {
            for (node, n) in list(&graph(doc, scope)["nodes"]).iter().enumerate() {
                let ty = text(&n["type"]);
                if extensions::lora_list(ty) {
                    report.skipped += 1;
                    continue;
                }
                let promoted = defs.iter().any(|d| d["id"] == ty);
                if !promoted && target(n).is_none() {
                    continue;
                }
                let keys = prompt::editor_names(defs, n, &cat[ty]);
                for (index, key) in keys.iter().enumerate() {
                    let (class, field, spec) = if promoted {
                        let Some(b) = bindings::resolve(defs, n, key, cat) else {
                            continue;
                        };
                        (b.class, b.field, b.spec)
                    } else {
                        (ty, key.as_str(), prompt::spec(&cat[ty], key))
                    };
                    if !supported(class, field) {
                        continue;
                    }
                    let Some(value) = controls::local(n, &keys, &n["widgets_values"], key) else {
                        if list(&n["inputs"]).iter().any(|p| {
                            !p["link"].is_null()
                                && (p["name"] == *key || p["widget"]["name"] == *key)
                        }) {
                            report.connected += 1;
                        } else {
                            report.skipped += 1;
                        }
                        continue;
                    };
                    let Some(old) = value.as_str().filter(|s| !s.is_empty()) else {
                        report.skipped += 1;
                        continue;
                    };
                    // 目录缺失和模型缺失是两种状态。动态控件和旧代理布局不能
                    // 只改一个保存值。具名记录不一致时留给原控件编辑器处理。
                    let conflict = keys.iter().filter(|k| *k == key).count() != 1
                        || n["widgets_values_named"]
                            .get(key)
                            .is_some_and(|v| v != value)
                        || !list(&n["properties"]["proxyWidgets"]).is_empty()
                        || crate::dynamic::enabled(&cat[class]);
                    let (state, suggested) = if conflict {
                        (State::Conflict, None)
                    } else {
                        if !prompt::options(spec).is_empty()
                            && (!controls::single(field, spec, value)
                                || !prompt::options(spec).iter().all(V::is_string))
                        {
                            report.skipped += 1;
                            continue;
                        }
                        let Some(pair) = classify(old, spec) else {
                            report.matched += 1;
                            continue;
                        };
                        pair
                    };
                    report.rows.push(Problem {
                        scope,
                        node,
                        id: n["id"].clone(),
                        class: class.into(),
                        field: field.into(),
                        key: key.clone(),
                        index,
                        old: old.into(),
                        state,
                        suggested,
                        mode: n["mode"].as_i64().unwrap_or_default(),
                        promoted,
                    });
                }
            }
        }
        report.rows.sort_by_key(|r| {
            (
                matches!(r.mode, 2 | 4),
                r.suggested.is_none(),
                !r.state.editable(),
            )
        });
        report
    }

    /// 事务准备阶段只在副本中改值。重新扫描当前图以拒绝变化的连线、目录、
    /// 控件顺序和旧值；完成后再次确认每一项都已通过，外层只需提交一个撤销点。
    pub fn changed(&self, doc: &V, cat: &V, choices: &[(usize, String)]) -> Result<V> {
        ensure!(!choices.is_empty(), "尚未勾选替换项");
        let current = Self::scan(doc, cat);
        ensure!(current.rows == self.rows, "工作流或目录已变动，请重新检查");
        let mut next = doc.clone();
        let mut seen = HashSet::new();
        for (i, name) in choices {
            let row = self.rows.get(*i).context("模型行已失效")?;
            ensure!(
                row.state.editable()
                    && relative(name)
                    && prompt::options(row.spec(cat)).iter().any(|v| v == name),
                "该文件已不在加载器的可选目录中"
            );
            ensure!(
                seen.insert((row.scope, row.node, &row.key)),
                "同一控件不能重复修改"
            );
            let n = &mut graph_mut(&mut next, row.scope)["nodes"][row.node];
            let values = &mut n["widgets_values"];
            if values.is_object() {
                values[&row.key] = json!(name);
            } else {
                *values.get_mut(row.index).context("控件位置已变化")? = json!(name);
            }
            if n["widgets_values_named"].is_object() {
                n["widgets_values_named"][&row.key] = json!(name);
            }
        }
        let after = Self::scan(&next, cat);
        ensure!(
            after.matched == current.matched + choices.len()
                && after.rows.len() + choices.len() == current.rows.len(),
            "替换后控件回读不一致，未应用更改"
        );
        Ok(next)
    }
}

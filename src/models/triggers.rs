//! 通过 LoRA Manager 的只读查询获取触发词，不调用会向所有浏览器会话
//! 广播更新的 POST。跨图时按编译路径解析各实例，在查询前排除共享控件冲突。
use super::*;
use serde_json::json;
use std::collections::HashMap;

fn origin<'a>(g: &'a V, p: &V) -> Option<(&'a V, usize)> {
    if p["link"].is_null() {
        return None;
    }
    let mut id = &p["link"];
    for _ in 0..=list(&g["nodes"]).len() {
        let l = list(&g["links"]).iter().find(|l| slot(l, 0) == id)?;
        let n = list(&g["nodes"]).iter().find(|n| &n["id"] == slot(l, 1))?;
        if n["type"] != "Reroute" {
            return Some((n, slot(l, 2).as_u64()? as usize));
        }
        id = &n["inputs"][0]["link"];
    }
    None
}

/// 调用网络前冻结目标和查询顺序。下标仅相对于生成计划时的文档快照有效。
pub struct Plan(Vec<(Option<usize>, usize, Vec<String>)>);

/// 栈可以重复使用同一输出。只在当前递归路径检测环，不能全局去重，否则重复的
/// 权重和触发词会消失。独立限制扇出，防止多层合并器把很小的文档展开成指数规模。
struct Trace<'a> {
    selected: &'a V,
    hit: bool,
    visiting: Vec<(&'a V, Vec<&'a V>)>,
    names: Vec<String>,
    left: usize,
}

impl<'a> Trace<'a> {
    fn visit(
        &mut self,
        resolver: &prompt::InputResolver<'a>,
        src: prompt::Source<'a>,
        root: bool,
    ) -> Result<()> {
        let node = src.node;
        self.hit |= std::ptr::eq(self.selected, node);
        self.left = self.left.checked_sub(1).context("外接 LoRA 栈展开过大")?;
        ensure!(
            self.visiting.len() < 64
                && !self.visiting.iter().any(|(n, path)| {
                    std::ptr::eq(*n, node)
                        && path.len() == src.path.len()
                        && path
                            .iter()
                            .zip(&src.path)
                            .all(|(a, b)| std::ptr::eq(*a, *b))
                }),
            "外接 LoRA 栈过深或存在循环"
        );
        let class = text(&node["type"]);
        let combiner = class == extensions::COMBINER;
        let list_node = extensions::lora_list(class);
        if root {
            ensure!(
                list_node && node["outputs"][src.port]["name"] == "trigger_words",
                "触发词来自运行时输入，无法静态同步"
            );
            if matches!(node["mode"].as_i64(), Some(2 | 4)) {
                return Ok(());
            }
        } else {
            ensure!(
                (combiner || class == extensions::STACKER)
                    && src.port == 0
                    && node["outputs"][src.port]["type"] == "LORA_STACK",
                "外部 LoRA 栈需要在执行时解析"
            );
        }
        self.visiting.push((node, src.path));
        let mut inputs = Vec::new();
        for p in list(&node["inputs"])
            .iter()
            .filter(|p| !p["link"].is_null())
        {
            let field = text(&p["name"]);
            if combiner {
                inputs.push((stack::order(field).context("未知 LoRA 栈端口")?, p));
            } else if field == "lora_stack" {
                inputs.push(((0, false), p));
            } else {
                ensure!(
                    !matches!(field, "loras" | "text"),
                    "外部 LoRA 列表需要在执行时解析"
                );
            }
        }
        inputs.sort_by_key(|(k, _)| *k);
        for (_, p) in inputs {
            let upstream = resolver
                .upstream(&self.visiting.last().unwrap().1, &p["link"])?
                .context("无法解析外接 LoRA 栈，请核对连线")?;
            self.visit(resolver, upstream, false)?;
        }
        self.visiting.pop();
        if list_node {
            let keys = extensions::keys(node).context("未知 LoRA 控件布局")?;
            let pos = keys
                .iter()
                .position(|k| k == "loras")
                .context("找不到 LoRA 列表")?;
            let rows = node["widgets_values"][pos]
                .as_array()
                .context("无效 LoRA 列表")?;
            self.left = self
                .left
                .checked_sub(rows.len())
                .context("外接 LoRA 栈展开过大")?;
            // 与上游 get("active", False) 一致，缺少开关的行不应发起查询。
            for r in rows.iter().filter(|r| r["active"] == true) {
                let name = stem(text(&r["name"]));
                ensure!(relative(&name), "只允许查询模型库相对名称");
                self.names.push(name);
            }
        }
        Ok(())
    }
}

pub fn plan(doc: &V, catalog: &V, sub: Option<usize>, index: usize) -> Result<Plan> {
    let selected = &graph(doc, sub)["nodes"][index];
    let mut targets = std::collections::BTreeMap::<_, Vec<_>>::new();
    let (resolver, routes) =
        prompt::input_origins(doc, catalog, extensions::TRIGGER, "trigger_words")?;
    for route in routes {
        let g = graph(doc, route.sub);
        let n = &g["nodes"][route.index];
        // 编译器会去掉禁用节点。保留同图直接禁用加载器时清空词组的行为。
        let source = route.source.or_else(|| {
            let p = list(&n["inputs"])
                .iter()
                .find(|p| p["name"] == "trigger_words")?;
            let (node, port) =
                origin(g, p).filter(|(l, _)| matches!(l["mode"].as_i64(), Some(2 | 4)))?;
            Some(prompt::Source {
                node,
                port,
                path: vec![],
            })
        });
        let mut trace = Trace {
            selected,
            hit: std::ptr::eq(selected, n),
            visiting: vec![],
            names: vec![],
            left: 4096,
        };
        let result = source
            .context("共享触发词节点存在未连接或无法解析的实例，未修改")
            .and_then(|src| trace.visit(&resolver, src, true))
            .map(|_| trace.names);
        // 与所选节点无关的运行时列表不能阻止同步其他独立的支路。
        targets
            .entry((route.sub, route.index))
            .or_default()
            .push((trace.hit, result));
    }
    let mut requests = vec![];
    for ((scope, i), sources) in targets {
        if !sources.iter().any(|(hit, _)| *hit) {
            continue;
        }
        // 同一个加载器定义的两个实例也可能接到不同的外层栈，逐条比较实际顺序。
        let mut names = sources.into_iter().map(|(_, r)| r);
        let first = names.next().unwrap()?;
        for other in names {
            ensure!(
                other? == first,
                "共享触发词节点的各实例连接了不同 LoRA，请先拆分子图或统一列表"
            );
        }
        requests.push((scope, i, first));
    }
    ensure!(
        !requests.is_empty(),
        "请连接 LoRA Manager 的 trigger_words 输出和触发词节点"
    );
    Ok(Plan(requests))
}

fn query(agent: &ureq::Agent, base: &str, name: &str) -> Result<Vec<String>> {
    let mut url = Url::parse(&format!("{base}/api/lm/loras/get-trigger-words"))?;
    url.query_pairs_mut().append_pair("name", name);
    let data: V = agent
        .get(url.as_str())
        .call()?
        .body_mut()
        .with_config()
        .limit(1 << 20)
        .read_json()?;
    ensure!(data["success"] == true, "后端未返回触发词");
    let words = data["trigger_words"].as_array().context("触发词格式错误")?;
    words
        .iter()
        .map(|v| v.as_str().map(str::to_owned).context("触发词不是字符串"))
        .collect()
}

mod tags;
pub use tags::changed;
use tags::update;

pub fn sync(base: &str, doc: &V, plan: Plan) -> Result<V> {
    let mut result = doc.clone();
    let mut cache = HashMap::new();
    let agent = backend::http();
    for (sub, i, names) in plan.0 {
        let mut words = vec![];
        // 重复引用只请求一次，但拼接次数由连线决定。限制展开后的总量，
        // 防止单个大响应被多路复用后占满内存。
        let mut bytes = 0usize;
        for name in names {
            if !cache.contains_key(&name) {
                cache.insert(name.clone(), query(&agent, base, &name)?);
            }
            for word in &cache[&name] {
                bytes += word.len() + 3;
                ensure!(
                    bytes <= 4 << 20 && words.len() < 16384,
                    "外接栈触发词过多，未写回"
                );
                words.push(word.clone());
            }
        }
        update(
            &mut graph_mut(&mut result, sub)["nodes"][i],
            &words.join(",, "),
        )?;
    }
    Ok(result)
}

#[test]
fn lora_stack_preserve_duplicate_tags() -> Result<()> {
    let mut doc = parse(include_str!("../../examples/lora-stack.json"))?;
    let node = &mut doc["nodes"][5];
    node["widgets_values"][3][3]["active"] = json!(false);
    node["widgets_values"][3][3]["items"][1]["active"] = json!(false);
    node["widgets_values"][3][4]["strength"] = json!(0.85);
    let message = text(&node["widgets_values"][4]).to_owned();
    update(node, &message)?;
    let old = node["widgets_values"].clone();
    update(node, text(&old[4]))?;
    assert_eq!(node["widgets_values"], old);
    Ok(())
}

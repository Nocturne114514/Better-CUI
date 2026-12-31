//! 对照 Comfy.DynamicPrompts。抽取发生在生成执行参数时，不能改画布、历史元数据
//! 或普通 STRING。尤其不能在重绘、保存工作流和导出同一份 API 快照时重新抽取。
use crate::{graph::text, prompt};
use anyhow::{Result, ensure};
use serde_json::Value as V;
use std::borrow::Cow;

/// 原版先移除块注释与行注释，再处理转义和花括号。行尾包括 JS 的两种
/// Unicode 换行符，换行本身应保留。未闭合的 /* 保留，不截断后面的正文。
fn uncomment(s: &str) -> Cow<'_, str> {
    let mut rest = s;
    let mut kept = 0;
    let mut out = String::new();
    let mut possible_end = true;
    while let Some(i) = rest.find('/') {
        rest = &rest[i..];
        if let Some(line) = rest.strip_prefix("//") {
            out.push_str(&s[kept..s.len() - rest.len()]);
            rest = &line[line
                .find(['\r', '\n', '\u{2028}', '\u{2029}'])
                .unwrap_or(line.len())..];
        } else if possible_end && let Some(block) = rest.strip_prefix("/*") {
            let Some(end) = block.find("*/") else {
                // 后续的起始符也不会有结束符，避免反复扫描整个余串。
                possible_end = false;
                rest = &rest[1..];
                continue;
            };
            out.push_str(&s[kept..s.len() - rest.len()]);
            rest = &block[end + 2..];
        } else {
            rest = &rest[1..];
            continue;
        }
        kept = s.len() - rest.len();
    }
    if kept == 0 {
        return Cow::Borrowed(s);
    }
    out.push_str(&s[kept..]);
    Cow::Owned(out)
}

/// 只记录本层分隔符。先计数再定位被选中的片段，内存不会随竖线个数增长。
/// 浏览器把文件末尾视为缺失的右括号，允许空分支和未完成的输入。
fn parts(s: &str) -> impl Iterator<Item = (&str, usize)> {
    let mut chars = s.char_indices();
    let mut depth = 0usize;
    let mut start = 0;
    let mut finished = false;
    std::iter::from_fn(move || {
        if finished {
            return None;
        }
        while let Some((i, ch)) = chars.next() {
            match ch {
                '\\' => {
                    chars.next();
                }
                '{' => depth += 1,
                '}' if depth > 0 => depth -= 1,
                '}' | '|' if depth == 0 => {
                    finished = ch == '}';
                    let segment = &s[start..i];
                    start = i + 1;
                    return Some((segment, start));
                }
                _ => {}
            }
        }
        finished = true;
        Some((&s[start..], s.len()))
    })
}

/// 每层递归都先去注释、只展开抽中的子树，最后解开这一层的转义。
/// pick 的返回值必须小于参数。测试可固定分位点，不依赖浏览器和 Rust 的随机序列。
fn render(s: &str, depth: usize, pick: &mut impl FnMut(usize) -> usize) -> Result<String> {
    ensure!(depth <= 64, "动态提示词嵌套超过 64 层");
    let body = uncomment(s);
    let mut rest = body.as_ref();
    // 深层表达式只生成一个很短的结果时，不在每一层重复预留整份模板的大小。
    let mut out = String::with_capacity(body.len().min(4096));
    while let Some(at) = rest.find(['\\', '{']) {
        out.push_str(&rest[..at]);
        if rest.as_bytes()[at] == b'\\' {
            // 与 JS 字符串越界拼接一致。转义的花括号不能触发选项解析。
            let mut chars = rest[at + 1..].chars();
            out.push('\\');
            if let Some(ch) = chars.next() {
                out.push(ch);
            } else {
                out.push_str("undefined");
            }
            rest = chars.as_str();
        } else {
            let block = &rest[at + 1..];
            let (count, end) = parts(block).fold((0, 0), |(n, _), (_, next)| (n + 1, next));
            let (choice, _) = parts(block).nth(pick(count)).unwrap();
            out.push_str(&render(choice, depth + 1, pick)?);
            rest = &block[end..];
        }
    }
    out.push_str(rest);
    if !out.contains('\\') {
        return Ok(out);
    }
    let mut result = String::with_capacity(out.len());
    let mut chars = out.chars().peekable();
    while let Some(ch) = chars.next() {
        if ch != '\\' || !matches!(chars.peek(), Some('{' | '}' | '|')) {
            result.push(ch);
        }
    }
    Ok(result)
}

/// 保存的原文只属于一次导出预览。使用展开后的完整路径区分共享子图实例。
pub struct Field {
    pub id: String,
    pub key: String,
    template: String,
}

fn draw(template: &str) -> Result<String> {
    render(template, 0, &mut |n| rand::random_range(0..n))
}

/// 在连线覆盖默认值后处理，避免重写被遮住的文本或 [节点, 槽] 引用。
/// 参数节点和提升到子图实例的字面值按最终消费者的控件声明解释。
pub fn apply(api: &mut V, catalog: &V, mut preview: Option<&mut Vec<Field>>) -> Result<()> {
    for (id, node) in api.as_object_mut().unwrap() {
        let class = text(&node["class_type"]).to_owned();
        let meta = &catalog[&class];
        for (key, spec) in prompt::fields(meta) {
            if spec[0] != "STRING" || spec[1]["dynamicPrompts"] != true || !prompt::widget(spec) {
                continue;
            }
            let Some(s) = node["inputs"][key].as_str() else {
                continue;
            };
            if !s.contains(['{', '\\']) && !s.contains("//") && !s.contains("/*") {
                continue;
            }
            let value = draw(s)
                .map_err(|err| crate::issues::Issue::local(id, &class, key, err.to_string()))?;
            if let Some(fields) = preview.as_deref_mut() {
                fields.push(Field {
                    id: id.clone(),
                    key: key.clone(),
                    template: s.to_owned(),
                });
            }
            node["inputs"][key] = V::String(value);
        }
    }
    Ok(())
}

/// 同时替换全部结果，避免有分支超过深度上限时出现一半新、一半旧的快照。
pub fn redraw(api: &mut V, fields: &[Field]) -> Result<()> {
    let values = fields
        .iter()
        .map(|f| draw(&f.template))
        .collect::<Result<Vec<_>>>()?;
    for (f, value) in fields.iter().zip(values) {
        api[&f.id]["inputs"][&f.key] = V::String(value);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn dynamic_prompt_parse() -> Result<()> {
        for (source, first, last) in [
            ("{||c}|{x|}{}", "|x", "c|"),
            ("红{林|{海|山}}🌙{a|b}", "红林🌙a", "红山🌙b"),
            (r"\{a\|b\} {a\|b|c}", "{a|b} a|b", "{a|b} c"),
            (
                "A//hide\r\nB/*x\ny*/C//d\u{2028}尾",
                "A\r\nBC\u{2028}尾",
                "A\r\nBC\u{2028}尾",
            ),
            ("{a|b", "a", "b"),
            ("/* x //y\n}", "/* x \n}", "/* x \n}"),
        ] {
            assert_eq!(render(source, 0, &mut |_| 0)?, first);
            assert_eq!(render(source, 0, &mut |n| n - 1)?, last);
        }
        let deep = "{".repeat(20000);
        assert!(render(&deep, 0, &mut |_| 0).is_err());
        // 未选到的深层分支只做括号配对，不递归处理。
        assert_eq!(render(&format!("{{ok|{deep}"), 0, &mut |_| 0)?, "ok");
        Ok(())
    }

    #[test]
    fn dynamic_prompt_gate_and_atomic_redraw() -> Result<()> {
        let m = json!({"X":{"input":{"required":{
            "text":["STRING",{"dynamicPrompts":true}],
            "literal":["STRING",{"dynamicPrompts":false}],
            "forced":["STRING",{"dynamicPrompts":true,"forceInput":true}],
            "filename":["STRING"]
        },"optional":{"option":["STRING",{"dynamicPrompts":true}]}}}});
        let mut api = json!({"2:3":{"class_type":"X","inputs":{
            "text":"{b}","literal":"{b}","forced":"{b}","filename":"{b}","option":"a//hidden"}},
            "4:3":{"class_type":"X","inputs":{"text":["2:3",0],"option":null}}});
        let mut fields = Vec::new();
        apply(&mut api, &m, Some(&mut fields))?;
        assert_eq!(fields.len(), 2);
        assert_eq!(
            api["2:3"]["inputs"],
            json!({"text":"b","literal":"{b}","forced":"{b}","filename":"{b}","option":"a"})
        );
        assert_eq!(api["4:3"]["inputs"]["text"], json!(["2:3", 0]));
        let prior = api.clone();
        fields[0].template = "new".into();
        fields[1].template = "{".repeat(65);
        assert!(redraw(&mut api, &fields).is_err());
        assert_eq!(api, prior);
        Ok(())
    }

    /// 样本和预期都来自本地合成案例的原版 graphToPrompt。固定抽取分位点仅在
    /// 这个测试入口生效，不为正式版增加环境开关或用种子控制浏览器独立的随机数。
    #[test]
    fn dynamic_prompt_browser() -> Result<()> {
        let Some(src) = std::env::var_os("BETTER_CUI_DYNAMIC_CASES") else {
            return Ok(());
        };
        let cases: V = serde_json::from_slice(&std::fs::read(src)?)?;
        for (i, row) in cases.as_array().unwrap().iter().enumerate() {
            let q = row["q"].as_f64().unwrap();
            let out = render(text(&row["source"]), 0, &mut |n| {
                (q * n as f64).floor() as usize
            })?;
            assert_eq!(out, text(&row["result"]), "case {i}");
        }
        Ok(())
    }

    /// 只读遍历真实图，合成文本替换在内存节点副本中完成。只报告汇总数，
    /// 既不上传用户值，也不将模板或展开结果写入测试日志。
    #[test]
    fn dynamic_prompt_local() -> Result<()> {
        use crate::graph::*;
        let (Some(dir), Ok(base)) = (
            std::env::var_os("BETTER_CUI_TEXT_WORKFLOWS"),
            std::env::var("BETTER_CUI_TEST_SERVER"),
        ) else {
            return Ok(());
        };
        ensure!(base == "http://127.0.0.1:18189", "只读隔离服务");
        let catalog = crate::backend::catalog(&base)?;
        let (mut files, mut graphs, mut declared, mut ready, mut checked) = (0, 0, 0, 0, 0);
        for file in std::fs::read_dir(dir)? {
            let path = file?.path();
            if !path
                .extension()
                .is_some_and(|x| x.eq_ignore_ascii_case("json"))
            {
                continue;
            }
            let doc = load(&path)?;
            files += 1;
            let Ok(original) = prompt::export_graph(&doc, &catalog) else {
                continue;
            };
            ready += 1;
            for sub in std::iter::once(None).chain((0..subgraphs(&doc).len()).map(Some)) {
                graphs += 1;
                let g = graph(&doc, sub);
                for (idx, n) in list(&g["nodes"]).iter().enumerate() {
                    let meta = &catalog[text(&n["type"])];
                    let names = prompt::names(n, meta);
                    for (i, key) in names.iter().enumerate() {
                        let spec = prompt::spec(meta, key);
                        if spec[0] != "STRING"
                            || spec[1]["dynamicPrompts"] != true
                            || !prompt::widget(spec)
                        {
                            continue;
                        }
                        declared += 1;
                        if !n["widgets_values"][i].is_string()
                            || list(&n["inputs"])
                                .iter()
                                .any(|p| p["name"] == *key && !p["link"].is_null())
                        {
                            continue;
                        }
                        let mut copy = doc.clone();
                        let node = &mut graph_mut(&mut copy, sub)["nodes"][idx];
                        node["widgets_values"][i] = json!("合成{样本|样本}/*hidden*/");
                        prompt::sync_fields(node, &names);
                        let fresh = prompt::export_graph(&copy, &catalog)?;
                        let mut edits = 0;
                        for (id, row) in fresh.as_object().unwrap() {
                            if row != &original[id] {
                                assert!(row["inputs"][key] == "合成样本");
                                let mut restored = row.clone();
                                restored["inputs"][key] = original[id]["inputs"][key].clone();
                                assert!(restored == original[id]);
                                edits += 1;
                            }
                        }
                        checked += edits;
                    }
                }
            }
        }
        println!(
            "dynamic_local files={files} exported={ready} graphs={graphs} fields={declared} instances={checked} submitted=0 files_written=0"
        );
        Ok(())
    }
}

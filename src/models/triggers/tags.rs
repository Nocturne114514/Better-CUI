//! TriggerWord Toggle 的本地状态。同步、切换分组和权重模式都由原始消息
//! 重建显示列表，执行图的加权文本不应成为下一次编辑时的标签名。
use super::*;
use std::collections::VecDeque;

/// 避免拆开形如 (blue, sky:1.20) 的表达式。未闭合括号保留到行末。
fn split(message: &str) -> impl Iterator<Item = &str> {
    let mut depth = 0usize;
    message
        .split(move |c| {
            match c {
                '(' => depth += 1,
                ')' => depth = depth.saturating_sub(1),
                ',' if depth == 0 => return true,
                _ => {}
            }
            false
        })
        .map(str::trim)
        .filter(|s| !s.is_empty())
}

/// 兼容把强度直接序列化进 text 的旧工作流。独立 strength 字段优先。
fn unpack(word: &str) -> (&str, Option<f64>) {
    let word = word.trim();
    if let Some((inner, s)) = word
        .strip_prefix('(')
        .and_then(|s| s.strip_suffix(')'))
        .and_then(|s| s.rsplit_once(':'))
        && !inner.is_empty()
        && !s.is_empty()
        && s.bytes().all(|b| b == b'.' || b.is_ascii_digit())
    {
        return (
            inner.trim(),
            s.parse::<f64>().ok().filter(|n| n.is_finite()),
        );
    }
    (word, None)
}

/// 一个输出可分叉再合并。同名词按旧列表顺序各取一次，子项只在自身组内匹配。
type Queue<'a> = HashMap<&'a str, VecDeque<&'a V>>;
fn previous(items: &[V], group: bool) -> Queue<'_> {
    let mut rows = Queue::new();
    for item in items {
        if let Some(name) = item["text"].as_str() {
            rows.entry(if group { unpack(name).0 } else { name })
                .or_default()
                .push_back(item);
        }
    }
    rows
}

fn take(rows: &mut Queue<'_>, word: &str, active: bool, strength: bool) -> V {
    let mut tag = rows
        .get_mut(word)
        .and_then(|items| items.pop_front())
        .cloned()
        .unwrap_or_else(|| json!({"active":active}));
    let parsed = unpack(text(&tag["text"])).1;
    tag["text"] = json!(word);
    tag["highlighted"] = json!(false);
    // 关闭强度后应立刻移除执行图中的加权括号，重新开启不会复活旧强度。
    if !strength || tag["strength"].is_null() {
        tag["strength"] = if strength { json!(parsed) } else { V::Null };
    }
    tag
}

/// 连续两个以上逗号分隔组，保留每个组内的原始空格作为匹配键。
fn groups(message: &str) -> impl Iterator<Item = &str> {
    let mut rest = message;
    std::iter::from_fn(move || {
        while !rest.is_empty() {
            let next = if let Some((head, tail)) = rest.split_once(",,") {
                rest = tail.trim_start_matches(',');
                head
            } else {
                std::mem::take(&mut rest)
            };
            if !next.trim().is_empty() {
                return Some(next.trim());
            }
        }
        None
    })
}

fn positions(n: &V) -> Result<[usize; 5]> {
    let keys = extensions::keys(n).context("未知触发词布局")?;
    let at = |name: &str| {
        keys.iter()
            .position(|k| k == name)
            .context("触发词字段缺失")
    };
    let indices = [
        at("group_mode")?,
        at("default_active")?,
        at("allow_strength_adjustment")?,
        at("toggle_trigger_words")?,
        at("orinalMessage")?,
    ];
    let v = &n["widgets_values"];
    ensure!(
        indices.iter().all(|&i| i < list(v).len()) && v[indices[3]].is_array(),
        "触发词控件不完整"
    );
    Ok(indices)
}

pub(super) fn update(n: &mut V, message: &str) -> Result<()> {
    let [mode, default, weight, tags, original] = positions(n)?;
    let v = &mut n["widgets_values"];
    let (enabled, strength) = (v[default] == true, v[weight] == true);
    let mut old = previous(list(&v[tags]), true);
    let mut next = Vec::new();
    if v[mode] == true {
        for word in groups(message) {
            let inherited = old
                .get(word)
                .and_then(|rows| rows.front())
                .is_some_and(|t| !t["items"].is_array());
            let mut tag = take(&mut old, word, enabled, strength);
            // 从平铺模式切换时，原有单词的开关还要传给子项。新组即使
            // 默认关闭，其子项仍应开启，日后只需点一次组开关。
            let child_active = !inherited || tag["active"] == true;
            let mut children = previous(list(&tag["items"]), false);
            let items = split(word)
                .map(|name| take(&mut children, name, child_active, false))
                .collect();
            tag["items"] = V::Array(items);
            next.push(tag);
        }
    } else {
        for word in split(message) {
            let mut tag = take(&mut old, word, enabled, strength);
            tag.as_object_mut().unwrap().remove("items");
            next.push(tag);
        }
    }
    v[tags] = V::Array(next);
    v[original] = json!(message);
    prompt::sync_named(n, &V::Null);
    Ok(())
}

/// 属性栏、画布布尔按钮、弹窗共用一笔可撤销编辑。切换默认值时，分组
/// 内独立关闭的成员不应被重新打开。没有原始消息的旧稿不做破坏性重建。
pub fn changed(old: &V, n: &mut V) -> Result<()> {
    if n["type"] != extensions::TRIGGER {
        return Ok(());
    }
    let [mode, default, weight, tags, original] = positions(n)?;
    let before = &old["widgets_values"];
    let v = &mut n["widgets_values"];
    if v[default] != before[default] {
        let enabled = v[default] == true;
        let grouped = v[mode] == true;
        for tag in v[tags].as_array_mut().unwrap() {
            ensure!(tag.is_object(), "触发词记录不完整");
            tag["active"] = json!(enabled);
            if !grouped {
                for child in tag
                    .get_mut("items")
                    .and_then(V::as_array_mut)
                    .into_iter()
                    .flatten()
                {
                    ensure!(child.is_object(), "触发词子项不完整");
                    child["active"] = json!(enabled);
                }
            }
        }
    }
    if v[mode] != before[mode] || v[weight] != before[weight] {
        let message = text(&v[original]).to_owned();
        if !message.is_empty() {
            update(n, &message)?;
        }
    }
    Ok(())
}

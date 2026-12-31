//! 提示词权重编辑。egui 以字符计数，Rust 字符串按 UTF-8 字节索引，浏览器使用
//! UTF-16 偏移。这里先在字符序列中确定选区，避免汉字与 emoji 导致替换错位。
use egui::text::{CCursor, CCursorRange};
use std::ops::Range;

fn enclosing(chars: &[char], at: usize) -> Option<Range<usize>> {
    // 在一对嵌套括号之间时先找最近的左括号，再从它起算匹配的右括号。
    let mut depth = 0;
    let left = (0..at).rev().find(|&i| {
        match chars[i] {
            ')' => depth += 1,
            '(' if depth == 0 => return true,
            '(' => depth -= 1,
            _ => {}
        }
        false
    })?;
    for (i, &c) in chars.iter().enumerate().skip(left + 1) {
        match c {
            '(' => depth += 1,
            ')' if depth == 0 => return Some(left..i + 1),
            ')' => depth -= 1,
            _ => {}
        }
    }
    None
}

/// 只识别末尾数字。时间如 12:30 属于正文，即使写在括号内也不把分钟当权重。
fn weighted(body: &str) -> (&str, f64) {
    if let Some((prefix, n)) = body.rsplit_once(':') {
        let hour = prefix.rsplit(char::is_whitespace).next().unwrap_or("");
        let digits = |s: &str| s.bytes().all(|b| b.is_ascii_digit());
        let clock = (1..=2).contains(&hour.len()) && digits(hour) && n.len() == 2 && digits(n);
        if !clock
            && !n.ends_with('.')
            && let Ok(weight) = n.parse::<f64>()
            && weight.is_finite()
        {
            return (prefix, weight);
        }
    }
    (body, 1.)
}

/// 保留原版的连续调整行为，返回替换后的整个选区。对空白处、跨行文本和无法安全
/// 表示的权重不做破坏性替换。输入范围来自光标状态，外部改文档后可能已失效。
pub(super) fn change(text: &mut String, range: CCursorRange, step: f64) -> Option<CCursorRange> {
    let chars: Vec<_> = text.chars().collect();
    let selection = range.as_sorted_char_range();
    let mut span = selection.start.0..selection.end.0;
    if span.end > chars.len() {
        return None;
    }
    if span.is_empty() {
        if let Some(group) = enclosing(&chars, span.start) {
            span = group;
        } else {
            let boundary = |c: char| c.is_whitespace() || ".,\\/!?%^*;:{}=-_`~()".contains(c);
            while span.start > 0 && !boundary(chars[span.start - 1]) {
                span.start -= 1;
            }
            while span.end < chars.len() && !boundary(chars[span.end]) {
                span.end += 1;
            }
        }
    }
    if !span.is_empty() && chars[span.end - 1] == ' ' {
        span.end -= 1;
    }
    if span.is_empty() {
        return None;
    }
    if !range.is_empty()
        && span.start > 0
        && chars[span.start - 1] == '('
        && chars.get(span.end) == Some(&')')
    {
        span.start -= 1;
        span.end += 1;
    }
    let selected: String = chars[span.clone()].iter().collect();
    if selected.contains(['\r', '\n']) {
        return None;
    }
    let body = selected
        .strip_prefix('(')
        .and_then(|s| s.strip_suffix(')'))
        .unwrap_or(&selected);
    let (word, current) = weighted(body);
    // 十位小数消除连续 0.05 步进带来的二进制浮点噪音，1 对应无权重标记。
    let weight = format!("{:.10}", current + step).parse::<f64>().ok()?;
    if !weight.is_finite() || weight == current {
        return None;
    }
    let new = if weight == 1. {
        word.to_owned()
    } else {
        format!("({word}:{weight})")
    };
    let start = chars[..span.start]
        .iter()
        .map(|c| c.len_utf8())
        .sum::<usize>();
    text.replace_range(start..start + selected.len(), &new);
    Some(CCursorRange::two(
        CCursor::new(span.start),
        CCursor::new(span.start + new.chars().count()),
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn unicode_weight_roundtrip() {
        let mut text = "🪶 花, 青山 流水".to_string();
        let range = change(&mut text, CCursorRange::one(CCursor::new(6)), 0.05).unwrap();
        assert_eq!(text, "🪶 花, (青山:1.05) 流水");
        change(&mut text, range, -0.05).unwrap();
        assert_eq!(text, "🪶 花, 青山 流水");
    }
    #[test]
    fn nested_and_numeric_labels() {
        for (s, at, expect) in [
            ("(wide (sky:1.2):0.8)", 8, "(wide (sky:1.25):0.8)"),
            ("(meet 12:30)", 2, "(meet 12:30:1.05)"),
            ("(sky:9.5e-1)", 2, "sky"),
        ] {
            let mut text = s.to_owned();
            change(&mut text, CCursorRange::one(CCursor::new(at)), 0.05).unwrap();
            assert_eq!(text, expect);
        }
    }
}

/// 与 scripts/compat/attention.py 共享期望值，连续快捷键必须沿用上次返回的选区。
#[test]
fn inline_weight_browser_cases() {
    let cases: Vec<(String, usize, usize, String, String)> =
        serde_json::from_str(include_str!("../../scripts/compat/attention.json")).unwrap();
    for (mut text, a, b, steps, expected) in cases {
        let mut cursor = CCursorRange::two(CCursor::new(a), CCursor::new(b));
        for step in steps.chars() {
            if let Some(next) = change(&mut text, cursor, if step == '+' { 0.05 } else { -0.05 }) {
                cursor = next;
            }
        }
        assert_eq!(text, expected);
    }
}
